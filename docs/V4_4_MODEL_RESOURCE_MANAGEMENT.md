# SON V4.4 — Model & VRAM Resource Management

**Crate:** [`son-models`](file:///C:/AI/SON/crates/son-models/src/resource_manager.rs) (`ModelResourceManager`)  
**Integration:** [`SonOrchestrator`](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs)

---

## 1. Design Goals for RTX 4060 Laptop GPU (8 GB VRAM)

Local 7B–8B quantized LLMs (`~5.2 GB`), vision-language models (`~5.8 GB`), 3B fast models (`~2.6 GB`), and embedding models (`~450 MB`) cannot safely stay resident simultaneously inside an 8 GB VRAM envelope. [`ModelResourceManager`](file:///C:/AI/SON/crates/son-models/src/resource_manager.rs#L48-L60) layers coordination above [`OllamaClient`](file:///C:/AI/SON/crates/son-models/src/ollama.rs) and [`GpuManager`](file:///C:/AI/SON/crates/son-models/src/gpu.rs) without duplicating inference transport.

---

## 2. Implemented Mechanisms

1. **Task-Aware Model Routing (`select_model_for_task`):**
   Routes `ModelTaskKind::Coding`, `Vision`, `Embedding`, `Conversation`, `StructuredPlanning`, and `Speech` cleanly, reusing an active resident primary model when compatible and honoring active user overrides (`active_model_override`).
2. **Adaptive Context Window Sizing (`select_context_window`):**
   Caps prompt `num_ctx` by task and system pressure instead of statically allocating oversized KV caches:
   - `Vision`: `2048`
   - `StructuredPlanning`: `base.clamp(2048, 4096)` (or `base.min(2048)` when `High`/`BatterySaver`)
   - `Coding` / `Conversation`: `base.min(4096)` (or `base.min(2048)` when constrained)
   - `Embedding` / `Speech`: `1024`
3. **Adaptive Prompt & History Budgets ([`SonOrchestrator`](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs)):**
   `turn_limit` and `fact_limit` scale down automatically under `High` pressure or `BatterySaver` mode (`3`/`6` turns vs `6`/`12` normal).
4. **Anti-Stampede Load Coalescing (`coordinate_model_load`):**
   Concurrent inference requests targeting the same unloaded model share a single `watch::channel` leader loading & registering model metadata (`architecture:context_length`) via `show_model`, incrementing `coalesced_loads` for waiting followers instead of issuing parallel cold loads.
5. **Single-Heavy-Model Discipline & Pressure Gating (`begin_inference`):**
   - Evicts stale non-embedding resident model reservations (`self.gpu.release`) when switching heavy models on an 8 GB VRAM card.
   - Blocks `nonessential` model loads when `AdaptiveResourceGovernor::evaluate_current().allow_new_expensive_model_loads` is `false` (HTTP 503 equivalent error), tracking `rejected_pressure_loads`.
   - Enforces a bounded `Semaphore` concurrency gate (`inference_gate`) and exposes `ModelInferenceGuard` RAII cleanup that decrements governor `active_inference`.
6. **Adaptive Batch Embeddings (`embed_adaptive`):**
   Chunks embedding batches according to `governor.evaluate_current().max_embedding_batch_size` (`clamp(1, 64)`) while preserving `OllamaClient` stampede-safe LRU embedding caching.
