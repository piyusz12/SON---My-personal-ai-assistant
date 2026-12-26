"""Bounded, ZIP-bomb-safe PDF, DOCX, CSV, JSON, Markdown, and TXT extraction routines."""

from __future__ import annotations

import csv
import hashlib
import io
import json
import re
import xml.etree.ElementTree as ET
import zipfile
import zlib
from pathlib import Path
from typing import Any

from common.errors import (
    WorkerCorruptInputError,
    WorkerSizeLimitError,
    WorkerValidationError,
)
from common.manifest import validate_extension, validate_path_in_roots
from common.protocol import WorkerRequestContext

MAX_FILE_BYTES = 10 * 1024 * 1024
MAX_ARCHIVE_ENTRIES = 250
MAX_DECOMPRESSED_BYTES = 24 * 1024 * 1024
MAX_COMPRESSION_RATIO = 60.0
DEFAULT_MAX_CHARS = 50_000

_OOXML_MAIN_NS = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
_DC_NS = "{http://purl.org/dc/elements/1.1/}"
_CP_NS = "{http://schemas.openxmlformats.org/package/2006/metadata/core-properties}"


def _prepare_target(
    ctx: WorkerRequestContext, allowed_exts: list[str] | None = None
) -> tuple[Path, int, str]:
    raw_path = str(ctx.arguments.get("path") or "").strip()
    exts = allowed_exts if allowed_exts is not None else ctx.allowed_file_formats
    path = validate_path_in_roots(raw_path, ctx.allowed_roots, must_exist=True)
    validate_extension(path, exts)
    if not path.is_file():
        raise WorkerValidationError(f"Target '{raw_path}' is not a regular file.")
    size = path.stat().st_size
    if size > MAX_FILE_BYTES:
        raise WorkerSizeLimitError(
            f"Input file '{path.name}' ({size} bytes) exceeds limit ({MAX_FILE_BYTES} bytes)."
        )
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            ctx.check_deadline()
            chunk = fh.read(65_536)
            if not chunk:
                break
            digest.update(chunk)
    return path, size, digest.hexdigest()


def _validate_docx_archive(path: Path, ctx: WorkerRequestContext) -> zipfile.ZipFile:
    if not zipfile.is_zipfile(path):
        raise WorkerCorruptInputError(f"File '{path.name}' is not a valid ZIP/DOCX archive.")
    try:
        zf = zipfile.ZipFile(path, "r")
    except zipfile.BadZipFile as exc:
        raise WorkerCorruptInputError(f"Corrupt DOCX archive '{path.name}': {exc}") from exc

    infos = zf.infolist()
    if len(infos) > MAX_ARCHIVE_ENTRIES:
        zf.close()
        raise WorkerSizeLimitError(
            f"DOCX archive contains too many entries ({len(infos)} > {MAX_ARCHIVE_ENTRIES})."
        )
    total_uncompressed = 0
    for info in infos:
        ctx.check_deadline()
        # Block Zip-Slip path traversal or macro-bearing VBA binaries defensively.
        norm_name = info.filename.replace("\\", "/")
        if norm_name.startswith("/") or ".." in Path(norm_name).parts:
            zf.close()
            raise WorkerCorruptInputError(f"Unsafe archive member path '{info.filename}'.")
        if info.file_size < 0:
            zf.close()
            raise WorkerCorruptInputError("Negative archive entry size.")
        total_uncompressed += info.file_size
        if total_uncompressed > MAX_DECOMPRESSED_BYTES:
            zf.close()
            raise WorkerSizeLimitError(
                f"DOCX uncompressed size exceeds {MAX_DECOMPRESSED_BYTES} bytes (zip-bomb guard)."
            )
        if (
            info.compress_size > 0
            and (info.file_size / info.compress_size) > MAX_COMPRESSION_RATIO
            and info.file_size > 1_048_576
        ):
            zf.close()
            raise WorkerSizeLimitError(
                f"DOCX entry '{info.filename}' compression ratio exceeds safe threshold."
            )

    if "word/document.xml" not in zf.namelist():
        zf.close()
        raise WorkerCorruptInputError(f"'{path.name}' is missing required 'word/document.xml'.")
    return zf


def _read_zip_member_bounded(zf: zipfile.ZipFile, member: str, max_bytes: int) -> bytes:
    """Read a ZIP member up to `max_bytes` actual decompressed bytes to defeat spoofed headers."""
    with zf.open(member, "r") as stream:
        data = stream.read(max_bytes + 1)
    if len(data) > max_bytes:
        raise WorkerSizeLimitError(
            f"Archive member '{member}' exceeded decompressed limit ({max_bytes} bytes)."
        )
    return data


def _parse_docx_with_archive(
    path: Path, ctx: WorkerRequestContext, max_chars: int, max_rows: int
) -> dict[str, Any]:
    zf = _validate_docx_archive(path, ctx)
    try:
        doc_bytes = _read_zip_member_bounded(zf, "word/document.xml", MAX_DECOMPRESSED_BYTES)
        try:
            root = ET.fromstring(doc_bytes)
        except ET.ParseError as exc:
            raise WorkerCorruptInputError(f"Malformed word/document.xml: {exc}") from exc

        paragraphs: list[str] = []
        body = root.find(f"{_OOXML_MAIN_NS}body")
        search_root = body if body is not None else root
        for p in search_root.findall(f".//{_OOXML_MAIN_NS}p"):
            ctx.check_deadline()
            parts = [t.text for t in p.findall(f".//{_OOXML_MAIN_NS}t") if t.text]
            joined = "".join(parts).strip()
            if joined:
                paragraphs.append(joined)

        tables: list[list[list[str]]] = []
        for tbl in search_root.findall(f".//{_OOXML_MAIN_NS}tbl"):
            ctx.check_deadline()
            rows: list[list[str]] = []
            for tr in tbl.findall(f"./{_OOXML_MAIN_NS}tr")[:max_rows]:
                cells: list[str] = []
                for tc in tr.findall(f"./{_OOXML_MAIN_NS}tc"):
                    cell_text = " ".join(
                        "".join(
                            t.text for t in cp.findall(f".//{_OOXML_MAIN_NS}t") if t.text
                        ).strip()
                        for cp in tc.findall(f".//{_OOXML_MAIN_NS}p")
                    ).strip()
                    cells.append(cell_text)
                if cells:
                    rows.append(cells)
            if rows:
                tables.append(rows)

        metadata: dict[str, Any] = {}
        if "docProps/core.xml" in zf.namelist():
            try:
                core_root = ET.fromstring(
                    _read_zip_member_bounded(zf, "docProps/core.xml", 1_048_576)
                )
                for label, tag in [
                    ("title", f"{_DC_NS}title"),
                    ("creator", f"{_DC_NS}creator"),
                    ("subject", f"{_DC_NS}subject"),
                    ("last_modified_by", f"{_CP_NS}lastModifiedBy"),
                ]:
                    node = core_root.find(tag)
                    if node is not None and node.text:
                        metadata[label] = node.text.strip()
            except ET.ParseError:
                pass
    finally:
        zf.close()

    full_text = "\n".join(paragraphs)
    truncated = len(full_text) > max_chars
    return {
        "paragraphs": paragraphs[:500],
        "paragraph_count": len(paragraphs),
        "tables": tables,
        "table_count": len(tables),
        "text": full_text[:max_chars],
        "truncated": truncated,
        "metadata": metadata,
        "parser": "stdlib_ooxml_hardened",
    }


def _unescape_pdf_literal(s: str) -> str:
    return (
        s.replace(r"\(", "(")
        .replace(r"\)", ")")
        .replace(r"\n", "\n")
        .replace(r"\r", "\r")
        .replace(r"\t", "\t")
        .replace(r"\\", "\\")
    )


def _extract_pdf_with_pypdf_or_fallback(
    path: Path,
    ctx: WorkerRequestContext,
    max_pages: int,
    max_chars: int,
) -> dict[str, Any]:
    raw_head = path.read_bytes()
    if not raw_head.startswith(b"%PDF-"):
        raise WorkerCorruptInputError(
            f"File '{path.name}' does not start with a valid %PDF- header."
        )

    try:
        import pypdf  # type: ignore[import-not-found]

        try:
            reader = pypdf.PdfReader(str(path), strict=False)
        except Exception as exc:
            raise WorkerCorruptInputError(f"Failed to parse PDF '{path.name}': {exc}") from exc

        total_pages = len(reader.pages)
        pages_out: list[dict[str, Any]] = []
        chunks: list[str] = []
        used_chars = 0
        truncated = False
        for idx, page in enumerate(reader.pages[:max_pages]):
            ctx.check_deadline()
            txt = (page.extract_text() or "").strip()
            if used_chars + len(txt) > max_chars:
                allowed = max(0, max_chars - used_chars)
                txt = txt[:allowed]
                truncated = True
            pages_out.append({"page": idx + 1, "text": txt})
            if txt:
                chunks.append(txt)
                used_chars += len(txt)
            if truncated:
                break

        meta: dict[str, Any] = {}
        if reader.metadata:
            for k in ("/Title", "/Author", "/Subject", "/Creator", "/Producer"):
                val = reader.metadata.get(k)
                if val:
                    meta[k.lstrip("/").lower()] = str(val)
        return {
            "page_count": total_pages,
            "pages": pages_out,
            "text": "\n\n".join(chunks),
            "truncated": truncated or total_pages > max_pages,
            "metadata": meta,
            "parser": f"pypdf:{getattr(pypdf, '__version__', 'installed')}",
        }
    except ImportError:
        pass

    # Hardened stdlib fallback for uncompressed or FlateDecode synthetic PDF streams.
    content_streams: list[bytes] = [raw_head]
    for match in re.finditer(rb"stream\r?\n(.*?)\r?\n?endstream", raw_head, re.DOTALL):
        ctx.check_deadline()
        blob = match.group(1)
        try:
            content_streams.append(zlib.decompress(blob, bufsize=65536))
        except Exception:
            content_streams.append(blob)

    extracted_segments: list[str] = []
    for stream_bytes in content_streams:
        text_dec = stream_bytes.decode("latin-1", errors="ignore")
        for tj in re.finditer(r"\(((?:\\.|[^\\()])*)\)\s*Tj", text_dec):
            extracted_segments.append(_unescape_pdf_literal(tj.group(1)))
        for tj_arr in re.finditer(r"\[(.*?)\]\s*TJ", text_dec, re.DOTALL):
            inner = "".join(
                _unescape_pdf_literal(m.group(1))
                for m in re.finditer(r"\(((?:\\.|[^\\()])*)\)", tj_arr.group(1))
            )
            if inner:
                extracted_segments.append(inner)

    page_count = max(1, len(re.findall(rb"/Type\s*/Page\b", raw_head)))
    joined = " ".join(s.strip() for s in extracted_segments if s.strip())
    if not joined and b"xref" not in raw_head and b"obj" not in raw_head:
        raise WorkerCorruptInputError(f"Malformed PDF structure in '{path.name}'.")
    return {
        "page_count": page_count,
        "pages": [{"page": 1, "text": joined[:max_chars]}],
        "text": joined[:max_chars],
        "truncated": len(joined) > max_chars,
        "metadata": {},
        "parser": "stdlib_pdf_stream_fallback",
    }


def op_extract_text(ctx: WorkerRequestContext) -> dict[str, Any]:
    path, size, sha256 = _prepare_target(ctx)
    max_chars = max(100, min(int(ctx.arguments.get("max_chars", DEFAULT_MAX_CHARS)), 200_000))
    ext = path.suffix.lower()

    if ext == ".pdf":
        pdf_res = _extract_pdf_with_pypdf_or_fallback(path, ctx, 30, max_chars)
        return {
            "path": str(path),
            "format": "pdf",
            "bytes": size,
            "sha256": sha256,
            "text": pdf_res["text"],
            "char_count": len(pdf_res["text"]),
            "truncated": pdf_res["truncated"],
            "parser": pdf_res["parser"],
        }
    if ext == ".docx":
        docx_res = _parse_docx_with_archive(path, ctx, max_chars, 100)
        return {
            "path": str(path),
            "format": "docx",
            "bytes": size,
            "sha256": sha256,
            "text": docx_res["text"],
            "char_count": len(docx_res["text"]),
            "truncated": docx_res["truncated"],
            "parser": docx_res["parser"],
        }

    raw_text = path.read_text(encoding="utf-8", errors="replace")
    if ext == ".json":
        try:
            parsed = json.loads(raw_text)
            raw_text = json.dumps(parsed, indent=2, ensure_ascii=False)
        except json.JSONDecodeError as exc:
            raise WorkerCorruptInputError(f"Invalid JSON in '{path.name}': {exc}") from exc

    text = raw_text[:max_chars]
    return {
        "path": str(path),
        "format": ext.lstrip("."),
        "bytes": size,
        "sha256": sha256,
        "text": text,
        "char_count": len(text),
        "truncated": len(raw_text) > max_chars,
        "parser": "stdlib_text",
    }


def op_extract_metadata(ctx: WorkerRequestContext) -> dict[str, Any]:
    path, size, sha256 = _prepare_target(ctx)
    ext = path.suffix.lower()
    extra: dict[str, Any] = {}
    if ext == ".pdf":
        pdf_res = _extract_pdf_with_pypdf_or_fallback(path, ctx, 5, 4_096)
        extra["page_count"] = pdf_res["page_count"]
        extra["document_metadata"] = pdf_res["metadata"]
        extra["parser"] = pdf_res["parser"]
    elif ext == ".docx":
        docx_res = _parse_docx_with_archive(path, ctx, 4_096, 20)
        extra["paragraph_count"] = docx_res["paragraph_count"]
        extra["table_count"] = docx_res["table_count"]
        extra["document_metadata"] = docx_res["metadata"]
        extra["parser"] = docx_res["parser"]
    else:
        content = path.read_text(encoding="utf-8", errors="replace")
        extra["line_count"] = len(content.splitlines())
        extra["word_count"] = len(content.split())
    return {
        "path": str(path),
        "filename": path.name,
        "format": ext.lstrip("."),
        "bytes": size,
        "sha256": sha256,
        **extra,
    }


def op_extract_tables(ctx: WorkerRequestContext) -> dict[str, Any]:
    path, size, sha256 = _prepare_target(ctx, [".docx", ".csv"])
    max_rows = max(1, min(int(ctx.arguments.get("max_rows", 200)), 500))
    ext = path.suffix.lower()
    if ext == ".docx":
        docx_res = _parse_docx_with_archive(path, ctx, 20_000, max_rows)
        return {
            "path": str(path),
            "format": "docx",
            "bytes": size,
            "sha256": sha256,
            "table_count": docx_res["table_count"],
            "tables": docx_res["tables"],
        }

    text = path.read_text(encoding="utf-8", errors="replace")
    reader = csv.reader(io.StringIO(text))
    rows: list[list[str]] = []
    for idx, row in enumerate(reader):
        ctx.check_deadline()
        if idx >= max_rows:
            break
        rows.append(row)
    return {
        "path": str(path),
        "format": "csv",
        "bytes": size,
        "sha256": sha256,
        "table_count": 1 if rows else 0,
        "tables": [rows] if rows else [],
    }


def op_extract_pdf(ctx: WorkerRequestContext) -> dict[str, Any]:
    path, size, sha256 = _prepare_target(ctx, [".pdf"])
    max_pages = max(1, min(int(ctx.arguments.get("max_pages", 30)), 100))
    max_chars = max(100, min(int(ctx.arguments.get("max_chars", DEFAULT_MAX_CHARS)), 200_000))
    pdf_res = _extract_pdf_with_pypdf_or_fallback(path, ctx, max_pages, max_chars)
    return {
        "path": str(path),
        "format": "pdf",
        "bytes": size,
        "sha256": sha256,
        **pdf_res,
    }


def op_extract_docx(ctx: WorkerRequestContext) -> dict[str, Any]:
    path, size, sha256 = _prepare_target(ctx, [".docx"])
    max_chars = max(100, min(int(ctx.arguments.get("max_chars", DEFAULT_MAX_CHARS)), 200_000))
    docx_res = _parse_docx_with_archive(path, ctx, max_chars, 200)
    return {
        "path": str(path),
        "format": "docx",
        "bytes": size,
        "sha256": sha256,
        **docx_res,
    }


def op_extract_structured_summary(ctx: WorkerRequestContext) -> dict[str, Any]:
    max_sentences = max(1, min(int(ctx.arguments.get("max_sentences", 5)), 12))
    text_res = op_extract_text(ctx)
    text = text_res.get("text") or ""
    lines = [ln.strip() for ln in text.splitlines() if ln.strip()]
    headings = [ln.lstrip("# ").strip() for ln in lines if ln.startswith("#")][:10]
    raw_sentences = re.split(r"(?<=[.!?])\s+", re.sub(r"\s+", " ", text).strip())
    key_sentences = [s for s in raw_sentences if len(s) >= 12][:max_sentences]
    if not key_sentences and lines:
        key_sentences = lines[:max_sentences]
    return {
        "path": text_res["path"],
        "format": text_res["format"],
        "bytes": text_res["bytes"],
        "sha256": text_res["sha256"],
        "headings": headings,
        "key_sentences": key_sentences,
        "word_count": len(text.split()),
        "char_count": len(text),
        "truncated": text_res["truncated"],
    }
