"""CPU-bounded AI/ML analytics, hybrid MMR reranking, tabular profiling, and RAG eval operations.

Uses `numpy` cleanly when available in optional `ml` group and provides deterministic pure-Python
fallbacks with bounded memory so it never competes with Ollama for RTX 4060 VRAM.
"""

from __future__ import annotations

import csv
import json
import math
import re
from collections import Counter
from typing import Any

from common.errors import WorkerCorruptInputError, WorkerSizeLimitError, WorkerValidationError
from common.manifest import validate_extension, validate_path_in_roots
from common.protocol import WorkerRequestContext

MAX_DOCS = 500
MAX_VECTORS = 2_000
MAX_DIM = 4_096
MAX_DATASET_BYTES = 10 * 1024 * 1024
_WORD_RE = re.compile(r"[a-z0-9_]+")


def _tokenize(text: str) -> list[str]:
    return _WORD_RE.findall(text.lower())


def _parse_bounded_int(raw: Any, default: int, minimum: int, maximum: int, name: str) -> int:
    """Strictly parse a non-boolean integer argument clamped to `[minimum, maximum]`."""
    val = default if raw is None else raw
    if isinstance(val, bool):
        raise WorkerValidationError(f"'{name}' must be an integer, not a boolean.")
    try:
        parsed = int(val)
    except (TypeError, ValueError) as exc:
        raise WorkerValidationError(f"'{name}' must be an integer.") from exc
    return max(minimum, min(parsed, maximum))


def op_rerank_documents(ctx: WorkerRequestContext) -> dict[str, Any]:
    query = str(ctx.arguments.get("query") or "").strip()
    docs = ctx.arguments.get("documents")
    if not query:
        raise WorkerValidationError("'query' must not be empty.")
    if not isinstance(docs, list) or not docs:
        raise WorkerValidationError("'documents' must be a non-empty list.")
    if len(docs) > MAX_DOCS:
        raise WorkerSizeLimitError(
            f"At most {MAX_DOCS} candidate documents are supported per call."
        )

    top_k = _parse_bounded_int(ctx.arguments.get("top_k"), 5, 1, len(docs), "top_k")

    try:
        lam_raw = ctx.arguments.get("diversity_lambda", 0.7)
        if isinstance(lam_raw, bool):
            raise ValueError("bool is not a valid diversity_lambda")
        lam_f = float(lam_raw)
    except (TypeError, ValueError) as exc:
        raise WorkerValidationError("'diversity_lambda' must be a finite number.") from exc
    if not math.isfinite(lam_f):
        raise WorkerValidationError("'diversity_lambda' must be finite (not NaN or Inf).")
    lam = max(0.0, min(lam_f, 1.0))

    parsed_docs: list[tuple[str, str, list[str]]] = []
    for idx, item in enumerate(docs):
        ctx.check_deadline()
        if isinstance(item, dict):
            doc_id = str(item.get("id", idx))
            txt = str(item.get("text") or item.get("content") or "")
        else:
            doc_id = str(idx)
            txt = str(item)
        parsed_docs.append((doc_id, txt, _tokenize(txt)))

    q_tokens = _tokenize(query)
    n_docs = len(parsed_docs)
    avg_len = max(1.0, sum(len(t) for _, _, t in parsed_docs) / n_docs)
    df: Counter[str] = Counter()
    for _, _, toks in parsed_docs:
        df.update(set(toks))

    # Compute normalized BM25-inspired relevance scores.
    rel_scores: list[float] = []
    k1 = 1.5
    b = 0.75
    for _, _, toks in parsed_docs:
        tf = Counter(toks)
        dl = len(toks)
        score = 0.0
        for qt in q_tokens:
            if qt not in tf:
                continue
            idf = math.log(1.0 + (n_docs - df[qt] + 0.5) / (df[qt] + 0.5))
            freq = tf[qt]
            denom = freq + k1 * (1.0 - b + b * (dl / avg_len))
            score += idf * ((freq * (k1 + 1.0)) / max(1e-9, denom))
        rel_scores.append(score)

    max_rel = max(rel_scores) if rel_scores else 1.0
    norm_rel = [s / max(1e-9, max_rel) if max_rel > 0 else 0.0 for s in rel_scores]
    doc_sets = [set(t) for _, _, t in parsed_docs]
    doc_lens = [len(s) for s in doc_sets]

    # Maximal Marginal Relevance (MMR) selection over normalized relevance & Jaccard similarity.
    # Avoid allocating a union set per pair by computing |A ∪ B| = |A| + |B| - |A ∩ B|.
    selected: list[int] = []
    remaining = list(range(n_docs))
    one_minus_lam = 1.0 - lam
    while remaining and len(selected) < top_k:
        ctx.check_deadline()
        best_pos = 0
        best_idx = remaining[0]
        best_mmr = -1e9
        for pos, cand in enumerate(remaining):
            if not selected:
                mmr = norm_rel[cand]
            else:
                max_sim = 0.0
                cset = doc_sets[cand]
                clen = doc_lens[cand]
                for sidx in selected:
                    slen = doc_lens[sidx]
                    if clen == 0 and slen == 0:
                        continue
                    inter = len(cset.intersection(doc_sets[sidx]))
                    if inter == 0:
                        continue
                    sim = inter / (clen + slen - inter)
                    if sim > max_sim:
                        max_sim = sim
                mmr = lam * norm_rel[cand] - one_minus_lam * max_sim
            if mmr > best_mmr:
                best_mmr = mmr
                best_idx = cand
                best_pos = pos
        selected.append(best_idx)
        remaining[best_pos] = remaining[-1]
        remaining.pop()

    ranked = [
        {
            "rank": rank + 1,
            "index": idx,
            "id": parsed_docs[idx][0],
            "relevance_score": round(rel_scores[idx], 6),
            "normalized_score": round(norm_rel[idx], 6),
            "preview": parsed_docs[idx][1][:240],
        }
        for rank, idx in enumerate(selected)
    ]
    return {
        "query": query,
        "candidate_count": n_docs,
        "top_k": len(ranked),
        "ranked": ranked,
    }


def op_score_embeddings(ctx: WorkerRequestContext) -> dict[str, Any]:
    q_raw = ctx.arguments.get("query_vector")
    c_raw = ctx.arguments.get("candidate_vectors")
    if not isinstance(q_raw, list) or not q_raw:
        raise WorkerValidationError("'query_vector' must be a non-empty numeric list.")
    if not isinstance(c_raw, list) or not c_raw:
        raise WorkerValidationError("'candidate_vectors' must be a non-empty 2D numeric list.")
    if len(q_raw) > MAX_DIM or len(c_raw) > MAX_VECTORS:
        raise WorkerSizeLimitError("Embedding dimensions or batch count exceed worker bounds.")

    dim = len(q_raw)
    top_k = _parse_bounded_int(ctx.arguments.get("top_k"), 10, 1, len(c_raw), "top_k")

    def _validate_vec(vec: Any, label: str) -> list[float]:
        if not isinstance(vec, list) or len(vec) != dim:
            raise WorkerValidationError(f"All {label} must share query_vector dimension.")
        out: list[float] = []
        for elem in vec:
            if isinstance(elem, bool) or not isinstance(elem, (int, float)):
                raise WorkerValidationError(f"{label} must contain only numeric values.")
            val = float(elem)
            if not math.isfinite(val):
                raise WorkerValidationError(f"{label} must contain only finite numbers.")
            out.append(val)
        return out

    q_vals = _validate_vec(q_raw, "query_vector")
    c_vals_list: list[list[float]] = []
    for vec in c_raw:
        ctx.check_deadline()
        c_vals_list.append(_validate_vec(vec, "candidate_vectors"))

    try:
        import numpy as np  # type: ignore[import-not-found]

        q_arr = np.asarray(q_vals, dtype=np.float32)
        c_arr = np.asarray(c_vals_list, dtype=np.float32)
        q_norm = float(np.linalg.norm(q_arr))
        if q_norm > 0.0:
            q_unit = q_arr / np.float32(q_norm)
            c_norms = np.linalg.norm(c_arr, axis=1)
            safe_norms = np.where(c_norms > 0.0, c_norms, np.float32(1.0))
            sims = (c_arr @ q_unit) / safe_norms
            sims = np.where(c_norms > 0.0, sims, np.float32(0.0))
        else:
            sims = np.zeros(len(c_vals_list), dtype=np.float32)
        if top_k < len(c_vals_list):
            top_part = np.argpartition(-sims, top_k - 1)[:top_k]
            order = top_part[np.argsort(-sims[top_part])]
        else:
            order = np.argsort(-sims)
        scored = [{"index": int(i), "cosine_similarity": round(float(sims[i]), 6)} for i in order]
        backend = f"numpy:{np.__version__}"
    except ImportError:
        q_norm = math.sqrt(sum(x * x for x in q_vals))
        pairs: list[tuple[int, float]] = []
        for idx, v_vals in enumerate(c_vals_list):
            ctx.check_deadline()
            v_norm = math.sqrt(sum(x * x for x in v_vals))
            sim = (
                (sum(a * b for a, b in zip(q_vals, v_vals, strict=True)) / (q_norm * v_norm))
                if (q_norm > 0 and v_norm > 0)
                else 0.0
            )
            pairs.append((idx, sim))
        pairs.sort(key=lambda t: t[1], reverse=True)
        scored = [{"index": idx, "cosine_similarity": round(sim, 6)} for idx, sim in pairs[:top_k]]
        backend = "stdlib_math"

    return {"dimension": dim, "candidate_count": len(c_raw), "backend": backend, "scores": scored}


def op_profile_tabular_dataset(ctx: WorkerRequestContext) -> dict[str, Any]:
    raw_path = str(ctx.arguments.get("path") or "").strip()
    path = validate_path_in_roots(raw_path, ctx.allowed_roots, must_exist=True)
    validate_extension(path, [".csv", ".json"])
    size = path.stat().st_size
    if size > MAX_DATASET_BYTES:
        raise WorkerSizeLimitError(f"Dataset '{path.name}' ({size} bytes) exceeds 10 MiB limit.")

    max_rows = _parse_bounded_int(ctx.arguments.get("max_rows"), 5000, 1, 20_000, "max_rows")
    rows: list[list[Any]] = []
    columns: list[str] = []

    if path.suffix.lower() == ".csv":
        with path.open("r", encoding="utf-8", errors="replace", newline="") as fh:
            reader = csv.reader(fh)
            header = next(reader, None)
            if header:
                columns = list(header)
                ncols = len(columns)
                for idx, r in enumerate(reader):
                    if (idx & 255) == 0:
                        ctx.check_deadline()
                    if idx >= max_rows:
                        break
                    if len(r) < ncols:
                        r.extend([None] * (ncols - len(r)))
                    rows.append(r)
    else:
        try:
            loaded = json.loads(path.read_text(encoding="utf-8"))
        except json.JSONDecodeError as exc:
            raise WorkerCorruptInputError(f"Malformed JSON dataset: {exc}") from exc
        if not isinstance(loaded, list):
            raise WorkerValidationError("JSON dataset must be a top-level list of row objects.")
        dict_rows: list[dict[str, Any]] = []
        col_set: set[str] = set()
        for idx, item in enumerate(loaded[:max_rows]):
            if (idx & 255) == 0:
                ctx.check_deadline()
            if isinstance(item, dict):
                dict_rows.append(item)
                for k in item:
                    ks = str(k)
                    if ks not in col_set:
                        col_set.add(ks)
                        columns.append(ks)
        rows = [[dr.get(c) for c in columns] for dr in dict_rows]

    profiles: dict[str, Any] = {}
    for col_idx, col in enumerate(columns[:100]):
        ctx.check_deadline()
        non_null = 0
        null_count = 0
        distinct: set[Any] = set()
        nums: list[float] = []
        for r in rows:
            val = r[col_idx] if col_idx < len(r) else None
            if val is None or (isinstance(val, str) and val.strip() == ""):
                null_count += 1
                continue
            non_null += 1
            if isinstance(val, (dict, list)):
                distinct.add(json.dumps(val, sort_keys=True, ensure_ascii=False))
            else:
                distinct.add(val)
            if isinstance(val, (int, float)) and not isinstance(val, bool):
                num = float(val)
                if math.isfinite(num):
                    nums.append(num)
            elif isinstance(val, str):
                try:
                    num = float(val)
                    if math.isfinite(num):
                        nums.append(num)
                except ValueError:
                    pass
        col_stat: dict[str, Any] = {
            "non_null": non_null,
            "nulls": null_count,
            "distinct_count": len(distinct),
            "inferred_type": "numeric" if nums and len(nums) == non_null else "string",
        }
        if nums:
            mean = sum(nums) / len(nums)
            var = sum((x - mean) ** 2 for x in nums) / len(nums)
            col_stat.update(
                {
                    "min": min(nums),
                    "max": max(nums),
                    "mean": round(mean, 4),
                    "stddev": round(math.sqrt(var), 4),
                }
            )
        profiles[col] = col_stat

    return {
        "path": str(path),
        "row_count": len(rows),
        "column_count": len(columns),
        "columns": profiles,
    }


def op_extract_structured_fields(ctx: WorkerRequestContext) -> dict[str, Any]:
    text = str(ctx.arguments.get("text") or "")
    if not text.strip():
        raise WorkerValidationError("'text' must not be empty.")
    target_fields = ctx.arguments.get("fields")
    if target_fields is not None and not isinstance(target_fields, list):
        raise WorkerValidationError("'fields' must be a list of field names when provided.")
    allowed_fields = (
        {str(tf).strip().lower() for tf in target_fields if str(tf).strip()}
        if target_fields
        else None
    )

    kv_pairs: dict[str, str] = {}
    for line in text.splitlines():
        if ":" in line:
            k, v = line.split(":", 1)
            k_clean = k.strip().lower().replace(" ", "_")
            v_clean = v.strip()
            if 1 <= len(k_clean) <= 48 and v_clean:
                if allowed_fields is None or k_clean in allowed_fields:
                    kv_pairs[k_clean] = v_clean

    urls = re.findall(r"https?://[^\s<>'\"]+", text)[:25]
    dates = re.findall(r"\b\d{4}-\d{2}-\d{2}\b", text)[:25]
    numbers = re.findall(r"(?<![A-Za-z_])-?\d+(?:\.\d+)?(?![A-Za-z_])", text)[:50]
    return {
        "fields": kv_pairs,
        "urls": urls,
        "iso_dates": dates,
        "numbers": [float(n) if "." in n else int(n) for n in numbers],
    }


def op_evaluate_retrieval_metrics(ctx: WorkerRequestContext) -> dict[str, Any]:
    cases = ctx.arguments.get("cases")
    if not isinstance(cases, list) or not cases:
        raise WorkerValidationError("'cases' must be a non-empty list.")
    k = _parse_bounded_int(ctx.arguments.get("k"), 5, 1, 100, "k")

    precisions: list[float] = []
    recalls: list[float] = []
    mrrs: list[float] = []
    ndcgs: list[float] = []

    for c in cases:
        ctx.check_deadline()
        if not isinstance(c, dict):
            raise WorkerValidationError(
                "Each case must be an object with relevant_ids and retrieved_ids."
            )
        rel = [str(x) for x in (c.get("relevant_ids") or [])]
        ret = [str(x) for x in (c.get("retrieved_ids") or [])][:k]
        rel_set = set(rel)
        if not rel_set:
            continue
        hits = [1 if rid in rel_set else 0 for rid in ret]
        hit_count = sum(hits)
        precisions.append(hit_count / k)
        recalls.append(hit_count / len(rel_set))

        rr = 0.0
        for idx, h in enumerate(hits, start=1):
            if h:
                rr = 1.0 / idx
                break
        mrrs.append(rr)

        dcg = sum(h / math.log2(idx + 1) for idx, h in enumerate(hits, start=1) if h)
        ideal_len = min(len(rel_set), k)
        idcg = sum(1.0 / math.log2(idx + 1) for idx in range(1, ideal_len + 1))
        ndcgs.append(dcg / idcg if idcg > 0 else 0.0)

    count = max(1, len(precisions))
    return {
        "k": k,
        "evaluated_cases": len(precisions),
        "precision_at_k": round(sum(precisions) / count, 4),
        "recall_at_k": round(sum(recalls) / count, 4),
        "mrr": round(sum(mrrs) / count, 4),
        "ndcg_at_k": round(sum(ndcgs) / count, 4),
    }
