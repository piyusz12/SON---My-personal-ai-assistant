"""Manifest introspection and fail-closed path/extension boundary checks."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from common.errors import WorkerPermissionError, WorkerValidationError


def load_local_manifest(worker_dir: Path) -> dict[str, Any]:
    """Loads `worker_manifest.json` adjacent to a worker entrypoint."""
    path = worker_dir / "worker_manifest.json"
    if not path.is_file():
        raise WorkerValidationError(f"Missing worker manifest at '{path}'")
    return json.loads(path.read_text(encoding="utf-8"))


def validate_path_in_roots(
    raw_path: str,
    allowed_roots: list[str],
    *,
    must_exist: bool = True,
) -> Path:
    """Canonicalizes `raw_path` and guarantees it resides strictly under `allowed_roots`."""
    if not raw_path or not isinstance(raw_path, str):
        raise WorkerValidationError("File path must be a non-empty string.")
    if ".." in Path(raw_path).parts:
        raise WorkerPermissionError(f"Parent traversal not permitted in path: '{raw_path}'")

    if not allowed_roots:
        raise WorkerPermissionError("Worker has zero declared allowed filesystem roots.")

    try:
        candidate = Path(raw_path).resolve(strict=must_exist)
    except FileNotFoundError as exc:
        raise WorkerValidationError(f"Target file not found: '{raw_path}'") from exc
    except OSError as exc:
        raise WorkerPermissionError(f"Cannot resolve target path '{raw_path}': {exc}") from exc

    canon_raw = str(candidate)
    if canon_raw.startswith("\\\\?\\"):
        canon_raw = canon_raw[4:]
    canon_str = canon_raw.lower()
    for root in allowed_roots:
        try:
            root_raw = str(Path(root).resolve(strict=False))
            if root_raw.startswith("\\\\?\\"):
                root_raw = root_raw[4:]
            root_resolved = root_raw.lower()
        except OSError:
            continue
        if (
            canon_str == root_resolved
            or canon_str.startswith(root_resolved.rstrip("\\/") + "\\")
            or canon_str.startswith(root_resolved.rstrip("\\/") + "/")
        ):
            return candidate

    raise WorkerPermissionError(f"Path '{raw_path}' is outside worker allowed_roots.")


def validate_extension(path: Path, allowed_formats: list[str]) -> None:
    """Rejects files whose suffix is not explicitly listed in `allowed_formats`."""
    if not allowed_formats:
        return
    ext = path.suffix.lower()
    normalized = [fmt.lower() for fmt in allowed_formats]
    if ext not in normalized:
        raise WorkerPermissionError(
            f"File format '{ext or '<none>'}' not permitted (allowed: {', '.join(normalized)})."
        )
