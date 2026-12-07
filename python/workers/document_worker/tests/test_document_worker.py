"""Comprehensive pytest suite for `document_worker` covering Phase 12 scenarios."""

from __future__ import annotations

import json
import struct
import subprocess
import sys
import zipfile
from pathlib import Path

_WORKERS_ROOT = Path(__file__).resolve().parents[2]
if str(_WORKERS_ROOT) not in sys.path:
    sys.path.insert(0, str(_WORKERS_ROOT))

from common.protocol import PROTOCOL_VERSION  # noqa: E402
from document_worker.worker import build_host  # noqa: E402


def _make_req(
    operation: str, arguments: dict, allowed_roots: list[str], *, allow_network: bool = False
) -> dict:
    return {
        "protocol_version": PROTOCOL_VERSION,
        "request_id": "req_doc_1",
        "worker_id": "document_worker",
        "operation": operation,
        "correlation_id": "corr_test",
        "deadline_ms": 10000,
        "arguments": arguments,
        "resource_budget": {
            "max_output_bytes": 1048576,
            "memory_budget_mb": 512,
            "max_duration_ms": 10000,
            "vram_budget_mb": 0,
        },
        "capability_permissions": {
            "allowed_roots": allowed_roots,
            "allowed_write_roots": [],
            "allowed_file_formats": [".pdf", ".docx", ".txt", ".md", ".csv", ".json"],
            "allow_network": allow_network,
            "allow_subprocess": False,
            "required_models": [],
        },
    }


def _create_synthetic_docx(
    target: Path, paragraphs: list[str], table_rows: list[list[str]]
) -> None:
    p_xml = "".join(f"<w:p><w:r><w:t>{p}</w:t></w:r></w:p>" for p in paragraphs)
    tr_xml = "".join(
        "<w:tr>"
        + "".join(f"<w:tc><w:p><w:r><w:t>{cell}</w:t></w:r></w:p></w:tc>" for cell in row)
        + "</w:tr>"
        for row in table_rows
    )
    doc_xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
        f"<w:body>{p_xml}<w:tbl>{tr_xml}</w:tbl></w:body></w:document>"
    )
    core_xml = (
        '<?xml version="1.0" encoding="UTF-8"?>'
        "<cp:coreProperties "
        'xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" '
        'xmlns:dc="http://purl.org/dc/elements/1.1/">'
        "<dc:title>Synthetic V4.7 Spec</dc:title><dc:creator>SON Unit Test</dc:creator>"
        "</cp:coreProperties>"
    )
    with zipfile.ZipFile(target, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        zf.writestr("[Content_Types].xml", "<Types/>")
        zf.writestr("word/document.xml", doc_xml)
        zf.writestr("docProps/core.xml", core_xml)


def _create_synthetic_pdf(target: Path, text: str) -> None:
    safe_txt = text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
    stream = f"BT /F1 12 Tf 72 720 Td ({safe_txt}) Tj ET".encode("latin-1")
    objs = [
        b"1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n",
        b"2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n",
        b"3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
        b"/Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj\n",
        f"4 0 obj << /Length {len(stream)} >> stream\n".encode("latin-1")
        + stream
        + b"\nendstream endobj\n",
        b"5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n",
    ]
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for o in objs:
        offsets.append(len(out))
        out.extend(o)
    xref_pos = len(out)
    out.extend(f"xref\n0 {len(objs) + 1}\n0000000000 65535 f \n".encode("ascii"))
    for off in offsets:
        out.extend(f"{off:010d} 00000 n \n".encode("ascii"))
    out.extend(
        f"trailer << /Size {len(objs) + 1} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n".encode(
            "ascii"
        )
    )
    target.write_bytes(bytes(out))


def test_handshake_and_docx_pdf_extraction(tmp_path: Path) -> None:
    host = build_host()
    hs = host.handle_request_dict(_make_req("__handshake__", {}, [str(tmp_path)]))
    assert hs["status"] == "ok"
    assert hs["result"]["worker_id"] == "document_worker"

    docx_path = tmp_path / "sample.docx"
    _create_synthetic_docx(
        docx_path,
        ["Hello SON V4.7.", "Polyglot architecture."],
        [["Lang", "Role"], ["Rust", "Core"]],
    )
    res_docx = host.handle_request_dict(
        _make_req("extract_docx", {"path": str(docx_path)}, [str(tmp_path)])
    )
    assert res_docx["status"] == "ok"
    assert "Hello SON V4.7." in res_docx["result"]["text"]
    assert res_docx["result"]["table_count"] == 1

    res_tbl = host.handle_request_dict(
        _make_req("extract_tables", {"path": str(docx_path)}, [str(tmp_path)])
    )
    assert res_tbl["status"] == "ok"
    assert res_tbl["result"]["tables"][0][1] == ["Rust", "Core"]

    pdf_path = tmp_path / "sample.pdf"
    _create_synthetic_pdf(pdf_path, "SON Polyglot PDF Verification")
    res_pdf = host.handle_request_dict(
        _make_req("extract_pdf", {"path": str(pdf_path)}, [str(tmp_path)])
    )
    assert res_pdf["status"] == "ok"
    assert "SON Polyglot PDF Verification" in res_pdf["result"]["text"]
    assert res_pdf["result"]["page_count"] == 1


def test_missing_corrupt_oversized_and_boundary_errors(tmp_path: Path) -> None:
    host = build_host()

    # Missing file
    missing = host.handle_request_dict(
        _make_req("extract_text", {"path": str(tmp_path / "none.txt")}, [str(tmp_path)])
    )
    assert missing["status"] == "error"
    assert missing["error_category"] == "invalid_request"

    # Corrupt PDF
    bad_pdf = tmp_path / "bad.pdf"
    bad_pdf.write_bytes(b"NOT_A_PDF_HEADER")
    corrupt = host.handle_request_dict(
        _make_req("extract_pdf", {"path": str(bad_pdf)}, [str(tmp_path)])
    )
    assert corrupt["status"] == "error"
    assert corrupt["error_category"] == "corrupt_input"

    # Path outside allowed_roots
    outside = tmp_path.parent / "outside.txt"
    outside.write_text("secret", encoding="utf-8")
    try:
        escaped = host.handle_request_dict(
            _make_req("extract_text", {"path": str(outside)}, [str(tmp_path)])
        )
        assert escaped["status"] == "error"
        assert escaped["error_category"] == "permission_denied"
    finally:
        outside.unlink(missing_ok=True)

    # Disallowed extension (.exe)
    exe_file = tmp_path / "evil.exe"
    exe_file.write_bytes(b"MZ")
    bad_ext = host.handle_request_dict(
        _make_req("extract_text", {"path": str(exe_file)}, [str(tmp_path)])
    )
    assert bad_ext["status"] == "error"
    assert bad_ext["error_category"] == "permission_denied"

    # Large file extraction truncation + metadata check
    big_txt = tmp_path / "large.txt"
    big_txt.write_text(("SON line data sentence here. " * 4000), encoding="utf-8")
    summary = host.handle_request_dict(
        _make_req("extract_structured_summary", {"path": str(big_txt)}, [str(tmp_path)])
    )
    assert summary["status"] == "ok"
    assert summary["result"]["truncated"] is True


def test_framed_stdio_roundtrip_over_real_subprocess(tmp_path: Path) -> None:
    worker_py = _WORKERS_ROOT / "document_worker" / "worker.py"
    txt = tmp_path / "framed.txt"
    txt.write_text("Framed protocol check passed.", encoding="utf-8")

    proc = subprocess.Popen(  # noqa: S603
        [sys.executable, "-I", "-B", str(worker_py)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    assert proc.stdin is not None and proc.stdout is not None

    def rpc(req: dict) -> dict:
        body = json.dumps(req).encode("utf-8")
        proc.stdin.write(struct.pack(">I", len(body)) + body)
        proc.stdin.flush()
        hdr = proc.stdout.read(4)
        assert len(hdr) == 4
        n = struct.unpack(">I", hdr)[0]
        return json.loads(proc.stdout.read(n).decode("utf-8"))

    hs = rpc(_make_req("__handshake__", {}, [str(tmp_path)]))
    assert hs["status"] == "ok"

    out = rpc(_make_req("extract_text", {"path": str(txt)}, [str(tmp_path)]))
    assert out["status"] == "ok"
    assert "Framed protocol check passed." in out["result"]["text"]

    sd = rpc(_make_req("__shutdown__", {}, [str(tmp_path)]))
    assert sd["status"] == "ok"
    assert proc.wait(timeout=5) == 0


def test_corrupt_docx_oversized_file_and_cancellation(tmp_path: Path) -> None:
    host = build_host()

    # Corrupted DOCX missing word/document.xml
    bad_docx = tmp_path / "broken.docx"
    with zipfile.ZipFile(bad_docx, "w") as zf:
        zf.writestr("hello.txt", "no document xml")
    res_bad = host.handle_request_dict(
        _make_req("extract_docx", {"path": str(bad_docx)}, [str(tmp_path)])
    )
    assert res_bad["status"] == "error"
    assert res_bad["error_category"] == "corrupt_input"

    # Oversized input (>10 MiB limit)
    huge_txt = tmp_path / "oversized.txt"
    with huge_txt.open("wb") as fh:
        fh.seek(10 * 1024 * 1024 + 64)
        fh.write(b"x")
    res_big = host.handle_request_dict(
        _make_req("extract_text", {"path": str(huge_txt)}, [str(tmp_path)])
    )
    assert res_big["status"] == "error"
    assert res_big["error_category"] == "size_limit_exceeded"

    # Pre-expired deadline cancellation check
    sample = tmp_path / "cancel.txt"
    sample.write_text("cancel check body", encoding="utf-8")
    req_cancel = _make_req("extract_text", {"path": str(sample)}, [str(tmp_path)])
    req_cancel["deadline_ms"] = -1
    # Note: handler enforces deadline inside check_deadline during read loop
    req_cancel["arguments"] = {"path": str(sample)}
    out_cancel = host.handle_request_dict(req_cancel)
    assert out_cancel["status"] == "cancelled"
    assert out_cancel["error_category"] == "cancelled"
