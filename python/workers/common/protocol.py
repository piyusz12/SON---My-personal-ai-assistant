"""Length-prefixed JSON protocol (`v1.0`) host loop for SON Python workers.

Architectural guarantees:
1. Captures the raw binary stdout handle privately BEFORE redirecting `sys.stdout` -> `sys.stderr`
   so accidental `print()` calls in libraries can never corrupt wire framing.
2. Installs a fail-closed socket wrapper whenever `allow_network=False` in worker policy/request.
3. Enforces maximum frame sizes on both reads and writes, tracks deadline cancellation hints,
   and returns structured `WorkerResponse` payloads including dependency metadata and RSS memory.
"""

from __future__ import annotations

import importlib.metadata
import importlib.util
import json
import os
import socket
import struct
import sys
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Any, BinaryIO

from common.errors import (
    WorkerCancelledError,
    WorkerError,
    WorkerPermissionError,
    WorkerSizeLimitError,
    WorkerValidationError,
)
from common.logging_utils import get_worker_logger, scrub_sensitive_text

PROTOCOL_VERSION = "1.0"
MAX_PROTOCOL_FRAME_BYTES = 16 * 1024 * 1024

_NETWORK_PATCHED = False
_ALLOW_NETWORK_STATE = False
_ORIG_SOCKET = socket.socket
_ORIG_CREATE_CONNECTION = socket.create_connection


def _is_loopback_addr(address: Any) -> bool:
    if isinstance(address, tuple) and address:
        host = str(address[0]).strip().lower()
        return host in ("127.0.0.1", "localhost", "::1")
    return False


class _PolicyGuardedSocket(_ORIG_SOCKET):
    """Socket subclass failing closed on external connections when `allow_network` is False."""

    def connect(self, address: Any) -> Any:
        if not _ALLOW_NETWORK_STATE and not _is_loopback_addr(address):
            raise WorkerPermissionError(
                f"Outbound network connection blocked by worker manifest policy: {address}"
            )
        return super().connect(address)

    def connect_ex(self, address: Any) -> int:
        if not _ALLOW_NETWORK_STATE and not _is_loopback_addr(address):
            raise WorkerPermissionError(
                f"Outbound network connection blocked by worker manifest policy: {address}"
            )
        return super().connect_ex(address)


def enforce_network_policy(*, allow_network: bool) -> None:
    """Enforces in-process socket fail-closed guard matching the worker's `allow_network` policy."""
    global _NETWORK_PATCHED, _ALLOW_NETWORK_STATE
    _ALLOW_NETWORK_STATE = bool(allow_network)
    if not _NETWORK_PATCHED:
        socket.socket = _PolicyGuardedSocket  # type: ignore[misc]

        def _guarded_create_connection(address: tuple[str, int], *args: Any, **kwargs: Any) -> Any:
            if not _ALLOW_NETWORK_STATE and not _is_loopback_addr(address):
                raise WorkerPermissionError(
                    f"Outbound network connection blocked by worker manifest policy: {address}"
                )
            return _ORIG_CREATE_CONNECTION(address, *args, **kwargs)

        socket.create_connection = _guarded_create_connection  # type: ignore[assignment]
        _NETWORK_PATCHED = True


def _get_process_rss_mb() -> float:
    """Best-effort current RSS in MiB without requiring third-party `psutil`."""
    try:
        if os.name == "nt":
            import ctypes
            from ctypes import wintypes

            class _ProcessMemoryCounters(ctypes.Structure):
                _fields_ = [
                    ("cb", wintypes.DWORD),
                    ("PageFaultCount", wintypes.DWORD),
                    ("PeakWorkingSetSize", ctypes.c_size_t),
                    ("WorkingSetSize", ctypes.c_size_t),
                    ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                    ("PagefileUsage", ctypes.c_size_t),
                    ("PeakPagefileUsage", ctypes.c_size_t),
                ]

            counters = _ProcessMemoryCounters()
            counters.cb = ctypes.sizeof(counters)
            k32 = ctypes.windll.kernel32
            k32.GetCurrentProcess.restype = ctypes.c_void_p
            k32.K32GetProcessMemoryInfo.argtypes = [
                ctypes.c_void_p,
                ctypes.POINTER(_ProcessMemoryCounters),
                wintypes.DWORD,
            ]
            k32.K32GetProcessMemoryInfo.restype = wintypes.BOOL
            handle = k32.GetCurrentProcess()
            if k32.K32GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
                return round(counters.WorkingSetSize / (1024.0 * 1024.0), 2)
    except Exception as exc:
        get_worker_logger("common").debug("RSS probe skipped: %s", exc)
    return 0.0


def inspect_packages(packages: list[str]) -> dict[str, str | None]:
    """Reports installed versions for `packages` safely without importing arbitrary code."""
    versions: dict[str, str | None] = {}
    for pkg in packages:
        try:
            versions[pkg] = importlib.metadata.version(pkg)
        except Exception:
            mod = pkg.replace("-", "_")
            versions[pkg] = "available" if importlib.util.find_spec(mod) is not None else None
    return versions


@dataclass
class WorkerRequestContext:
    """Validated per-invocation context passed to operation handlers."""

    request_id: str
    worker_id: str
    operation: str
    correlation_id: str
    deadline_ms: int
    arguments: dict[str, Any]
    resource_budget: dict[str, Any]
    capability_permissions: dict[str, Any]
    started_monotonic: float = field(default_factory=time.perf_counter)
    cancelled: threading.Event = field(default_factory=threading.Event)

    @property
    def allowed_roots(self) -> list[str]:
        roots = self.capability_permissions.get("allowed_roots", [])
        return [str(r) for r in roots if isinstance(r, str)]

    @property
    def allowed_write_roots(self) -> list[str]:
        roots = self.capability_permissions.get("allowed_write_roots", [])
        return [str(r) for r in roots if isinstance(r, str)]

    @property
    def allowed_file_formats(self) -> list[str]:
        fmts = self.capability_permissions.get("allowed_file_formats", [])
        return [str(f) for f in fmts if isinstance(f, str)]

    @property
    def max_output_bytes(self) -> int:
        val = int(self.resource_budget.get("max_output_bytes", 2 * 1024 * 1024))
        return max(1024, min(val, MAX_PROTOCOL_FRAME_BYTES))

    def check_deadline(self) -> None:
        """Raises `WorkerCancelledError` if co-operative timeout/cancel has tripped."""
        if self.cancelled.is_set():
            raise WorkerCancelledError("Request cancelled.")
        elapsed_ms = (time.perf_counter() - self.started_monotonic) * 1000.0
        if self.deadline_ms <= 0 or elapsed_ms > self.deadline_ms:
            raise WorkerCancelledError(f"Deadline {self.deadline_ms} ms exceeded.")


OperationHandler = Callable[[WorkerRequestContext], dict[str, Any]]


def read_exact(stream: BinaryIO, n: int) -> bytes:
    """Reads exactly `n` bytes from `stream`, returning empty bytes on clean EOF."""
    chunks: list[bytes] = []
    remaining = n
    while remaining > 0:
        chunk = stream.read(remaining)
        if not chunk:
            if not chunks:
                return b""
            raise EOFError("Truncated protocol frame while reading payload.")
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def encode_frame(payload: dict[str, Any], max_bytes: int = MAX_PROTOCOL_FRAME_BYTES) -> bytes:
    """Serializes `payload` as 4-byte BE length prefix + UTF-8 JSON with size ceiling."""
    raw = json.dumps(payload, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    if len(raw) > max_bytes:
        raise WorkerSizeLimitError(
            f"Serialized response ({len(raw)} bytes) exceeds max_output_bytes ({max_bytes})."
        )
    return struct.pack(">I", len(raw)) + raw


class WorkerHost:
    """Re-usable framed stdio server hosting manifest-declared operations for one Python worker."""

    def __init__(
        self,
        worker_id: str,
        version: str,
        required_packages: list[str] | None = None,
    ) -> None:
        self.worker_id = worker_id
        self.version = version
        self.required_packages = required_packages or []
        self.handlers: dict[str, OperationHandler] = {}
        self.logger = get_worker_logger(worker_id)

    def register(self, operation: str, fn: OperationHandler) -> None:
        """Registers an operation handler matching an operation in `worker_manifest.json`."""
        self.handlers[operation] = fn

    def handle_request_dict(self, raw: dict[str, Any]) -> dict[str, Any]:
        """Dispatches one parsed request dictionary (used by both stdio loop and tests)."""
        started = time.perf_counter()
        req_id = str(raw.get("request_id") or "")
        proto = str(raw.get("protocol_version") or "")
        wid = str(raw.get("worker_id") or self.worker_id)
        op = str(raw.get("operation") or "")
        max_out = int((raw.get("resource_budget") or {}).get("max_output_bytes", 2 * 1024 * 1024))
        max_out = max(1024, min(max_out, MAX_PROTOCOL_FRAME_BYTES))

        def _err(cat: str, msg: str, status: str = "error") -> dict[str, Any]:
            return {
                "protocol_version": PROTOCOL_VERSION,
                "request_id": req_id,
                "worker_id": self.worker_id,
                "status": status,
                "result": None,
                "error_category": cat,
                "error_message": scrub_sensitive_text(msg),
                "duration_ms": round((time.perf_counter() - started) * 1000.0, 2),
                "metadata": {"rss_mb": _get_process_rss_mb()},
            }

        if proto != PROTOCOL_VERSION:
            return _err("protocol_mismatch", f"Unsupported protocol_version '{proto}'.")
        if wid != self.worker_id:
            return _err(
                "worker_mismatch", f"Worker ID mismatch: expected '{self.worker_id}', got '{wid}'."
            )
        if not req_id:
            return _err("invalid_request", "Missing request_id.")

        perms = raw.get("capability_permissions") or {}
        allow_net = bool(perms.get("allow_network", False)) and (
            os.environ.get("SON_ALLOW_NETWORK", "0") == "1"
        )
        enforce_network_policy(allow_network=allow_net)

        if op == "__handshake__":
            req_pkgs = list(
                (raw.get("arguments") or {}).get("required_packages") or self.required_packages
            )
            deps = inspect_packages([str(p) for p in req_pkgs])
            return {
                "protocol_version": PROTOCOL_VERSION,
                "request_id": req_id,
                "worker_id": self.worker_id,
                "status": "ok",
                "result": {
                    "worker_id": self.worker_id,
                    "worker_version": self.version,
                    "python_version": (
                        f"{sys.version_info.major}.{sys.version_info.minor}.{sys.version_info.micro}"
                    ),
                    "operations": sorted(self.handlers.keys()),
                    "dependencies": deps,
                    "allow_network": allow_net,
                },
                "error_category": None,
                "error_message": None,
                "duration_ms": round((time.perf_counter() - started) * 1000.0, 2),
                "metadata": {"rss_mb": _get_process_rss_mb()},
            }

        if op == "__health__":
            return {
                "protocol_version": PROTOCOL_VERSION,
                "request_id": req_id,
                "worker_id": self.worker_id,
                "status": "ok",
                "result": {
                    "healthy": True,
                    "worker_id": self.worker_id,
                    "operations": sorted(self.handlers.keys()),
                    "rss_mb": _get_process_rss_mb(),
                },
                "error_category": None,
                "error_message": None,
                "duration_ms": round((time.perf_counter() - started) * 1000.0, 2),
                "metadata": {"rss_mb": _get_process_rss_mb()},
            }

        if op == "__shutdown__":
            return {
                "protocol_version": PROTOCOL_VERSION,
                "request_id": req_id,
                "worker_id": self.worker_id,
                "status": "ok",
                "result": {"shutting_down": True},
                "error_category": None,
                "error_message": None,
                "duration_ms": round((time.perf_counter() - started) * 1000.0, 2),
                "metadata": {"rss_mb": _get_process_rss_mb()},
            }

        handler = self.handlers.get(op)
        if handler is None:
            return _err("unknown_operation", f"Unsupported operation '{op}'.")

        args = raw.get("arguments")
        if not isinstance(args, dict):
            return _err("invalid_request", "arguments must be a JSON object.")

        raw_deadline = raw.get("deadline_ms")
        deadline_ms = int(raw_deadline) if raw_deadline is not None else 30_000
        ctx = WorkerRequestContext(
            request_id=req_id,
            worker_id=self.worker_id,
            operation=op,
            correlation_id=str(raw.get("correlation_id") or ""),
            deadline_ms=deadline_ms,
            arguments=args,
            resource_budget=dict(raw.get("resource_budget") or {}),
            capability_permissions=dict(perms),
            started_monotonic=started,
        )

        try:
            result = handler(ctx)
            resp = {
                "protocol_version": PROTOCOL_VERSION,
                "request_id": req_id,
                "worker_id": self.worker_id,
                "status": "ok",
                "result": result,
                "error_category": None,
                "error_message": None,
                "duration_ms": round((time.perf_counter() - started) * 1000.0, 2),
                "metadata": {"rss_mb": _get_process_rss_mb()},
            }
            # Pre-check serialized response ceiling so oversized outputs fail cleanly in-worker.
            _ = encode_frame(resp, max_bytes=max_out)
            return resp
        except WorkerCancelledError as exc:
            return _err("cancelled", exc.message, status="cancelled")
        except WorkerError as exc:
            return _err(exc.category, exc.message)
        except Exception as exc:
            self.logger.exception("Unhandled exception executing %s", op)
            return _err("internal_error", f"Worker error in '{op}': {exc}")

    def run_stdio_forever(self) -> int:
        """Runs the blocking length-prefixed stdin/stdout loop until EOF or `__shutdown__`."""
        # Redirect `sys.stdout` -> `sys.stderr` BEFORE handling any calls so accidental `print()`
        # inside third-party packages never breaks binary length-prefixed framing.
        proto_out: BinaryIO = sys.stdout.buffer
        proto_in: BinaryIO = sys.stdin.buffer
        sys.stdout = sys.stderr

        max_in = int(os.environ.get("SON_MAX_INPUT_BYTES", str(4 * 1024 * 1024)))
        max_in = max(1024, min(max_in, MAX_PROTOCOL_FRAME_BYTES))
        allow_net = os.environ.get("SON_ALLOW_NETWORK", "0") == "1"
        enforce_network_policy(allow_network=allow_net)

        self.logger.info("Worker '%s' started (protocol v%s)", self.worker_id, PROTOCOL_VERSION)

        while True:
            header = read_exact(proto_in, 4)
            if not header:
                break
            frame_len = struct.unpack(">I", header)[0]
            if frame_len == 0 or frame_len > max_in:
                err = {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": "",
                    "worker_id": self.worker_id,
                    "status": "error",
                    "result": None,
                    "error_category": "size_limit_exceeded",
                    "error_message": f"Incoming frame {frame_len} bytes outside 1..={max_in}",
                    "duration_ms": 0.0,
                    "metadata": {},
                }
                proto_out.write(encode_frame(err))
                proto_out.flush()
                return 2

            body = read_exact(proto_in, frame_len)
            if not body:
                break

            try:
                req = json.loads(body.decode("utf-8"))
                if not isinstance(req, dict):
                    raise WorkerValidationError("Frame root must be a JSON object.")
                resp = self.handle_request_dict(req)
            except Exception as exc:
                resp = {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": "",
                    "worker_id": self.worker_id,
                    "status": "error",
                    "result": None,
                    "error_category": "invalid_request",
                    "error_message": scrub_sensitive_text(f"Malformed JSON request: {exc}"),
                    "duration_ms": 0.0,
                    "metadata": {},
                }

            max_out = int(
                (
                    (req.get("resource_budget") if isinstance(locals().get("req"), dict) else None)
                    or {}
                ).get("max_output_bytes", 4 * 1024 * 1024)
            )
            try:
                frame = encode_frame(
                    resp, max_bytes=max(1024, min(max_out, MAX_PROTOCOL_FRAME_BYTES))
                )
            except WorkerSizeLimitError as exc:
                fallback = {
                    "protocol_version": PROTOCOL_VERSION,
                    "request_id": resp.get("request_id", ""),
                    "worker_id": self.worker_id,
                    "status": "error",
                    "result": None,
                    "error_category": exc.category,
                    "error_message": exc.message,
                    "duration_ms": resp.get("duration_ms", 0.0),
                    "metadata": {},
                }
                frame = encode_frame(fallback)

            proto_out.write(frame)
            proto_out.flush()

            if isinstance(locals().get("req"), dict) and req.get("operation") == "__shutdown__":
                break

        self.logger.info("Worker '%s' exiting cleanly", self.worker_id)
        return 0
