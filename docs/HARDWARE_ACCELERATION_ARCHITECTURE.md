# SON V6 — Hardware Acceleration & Performance Architecture

**Target Platform:** AMD Ryzen 7 7840HS (`8C/16T`) + NVIDIA RTX 4060 Laptop GPU (`8 GB` VRAM) + `16 GB` DDR5 + WD SN560 NVMe SSD + Windows 11.

---

## 1. Workload Placement & Accelerator Routing Matrix

| Workload | Primary Accelerator | Execution Policy & Justification |
|---|---|---|
| Local LLM Chat (`qwen3.5:4b`) | **RTX 4060 (CUDA)** | `100%` GPU via Ollama `cuda_v13`; `num_ctx=4096`, explicit `keep_alive` (`30m` chat default), `think=false` for immediate token streaming |
| Coding & Tool Execution (`mimo-v2.6`) | **RTX 4060 (CUDA)** | `100%` GPU (`~7.2 GB` VRAM used @ `4096` ctx); serialized behind `OLLAMA_MAX_LOADED_MODELS=1` with single-model VRAM coordination |
| Workflow Planning (`Qwen3:8b`) | **RTX 4060 (CUDA)** | `100%` GPU (`~6.3 GB` VRAM used @ `4096` ctx); low-temp deterministic structured JSON extraction |
| Vision & Grounding (`qwen3-vl:8b`) | **RTX 4060 (CUDA, hybrid overflow)** | `2048` ctx fits `100%` GPU (`7.77 GB` total VRAM); automatically drops to CPU offload only if higher ctx or desktop VRAM pressure demands it; proactively unloads competing LLM if needed |
| Semantic Embeddings (`nomic-embed-text:latest`) | **RTX 4060 (CUDA) + Rust LRU Cache** | `336 MB` model (`~90 ms` / batch-16 warm); LRU + SHA-256 + inflight coalescing serves hits in `<0.001 ms`; explicit short `keep_alive` / cleanup avoids stranding heavy LLM swaps |
| Vector Cosine Top-k Search | **Ryzen 7 7840HS (8C/16T Rayon + unrolled FP)** | Contiguous normalized `f32` memory index per collection eliminates `from_le_bytes` + SQLite row iteration overhead and splits large scans (`>=512` docs) across 16 hardware threads |
| Structured Memory Queries | **NVMe + SQLite WAL (`64 MB` mmap)** | Composite indexes turn `O(N)` `get_facts` scans into index-ordered top-k reads |
| Speech Recognition (`whisper-cli.exe`) | **Ryzen 7840HS / Whisper CUDA-if-built** | Pinned `-t <physical_cores>` (`8` threads) avoids SMT thrashing on CPU Whisper; `WinRT` / `System.Speech` offline English fallback |
| Image Pixel-Delta Verification | **Ryzen 7840HS Raw RGB Slice Scan** | Direct `&[u8]` chunked row scan replaces bounds-checked `get_pixel(x, y)` |
| Python AI/Doc Workers (`ai_ml_worker`, `document_worker`) | **Ryzen CPU + `numpy` (`float32`)** | Isolated subprocesses keep zero CUDA context overhead in Python so all `8 GB` VRAM stays dedicated to RTX 4060 Ollama inference |
| WPF Desktop UI (`SON.Desktop`) | **Windows GPU Composition (Tier 2)** | Real list virtualization (`ListBox`/`VirtualizingStackPanel` + `Recycling`), zero per-item `DropShadowEffect` shader passes in scrolling chat, hardware rendering preserved on Tier >= 1 adapters |

---

## 2. Investigated Hardware Boundaries (AMD 780M iGPU & Ryzen AI NPU)

- **AMD Radeon 780M iGPU (`32.0.32031.5009`):** Shares `16 GB` host DDR5 (`~5.9 GB` free under desktop load). Running Ollama across both RTX 4060 and 780M would degrade token throughput and exhaust system RAM. SON preserves Ollama's automatic `dropping integrated GPU` behavior (`OLLAMA_IGPU_ENABLE` unset).
- **AMD NPU Compute Accelerator (`32.0.20102.4480`):** Only accessible via AMD Ryzen AI / ONNX Vitis AI / DirectML stacks. Neither `onnxruntime-directml` nor small INT8 ONNX models exist in SON's current dependencies, and introducing an experimental multi-runtime NPU bridge offers zero measurable win over RTX 4060 CUDA (`69.5 tok/s`) or `0.1 ms` Rust SIMD CPU vector search. Kept documented as a future lightweight always-on KWS/VAD candidate.

---

## 3. Targeted Phase 2–7 Optimizations

1. **Ollama Client & Resource Coordination (`crates/son-models`, `crates/son-providers`, `crates/son-vision`):**
   - Pass explicit `keep_alive` in `/api/chat` and `/api/embed` (`30m` for active chat/coding/planner, concise `"60s"` for standalone `embed` bursts so `nomic-embed-text:latest` never needlessly stalls chat residency; plus helper `unload_model` / `warm_model`).
   - Replace per-token `serde_json::Value` DOM parsing in `OllamaClient::chat_stream` with a lightweight zero-overhead typed struct (`StreamNdjsonChunk`) + index cursor scan reducing allocator churn before `buf.drain`.
   - Reduce loopback offline fail-fast health timeout from `900 ms` to `250 ms` on loopback hosts (`127.0.0.1` / `localhost`) so offline telemetry probes never stall IPC calls for `612 ms`.
   - Coordinate explicit model eviction cleanly in `ModelResourceManager` before loading a different heavy 8B/9B model (especially `qwen3-vl:8b` where free VRAM drops to `183 MiB`).
2. **Rust CPU, Memory & Storage Acceleration (`crates/son-memory`, `crates/son-vision`, `crates/son-voice`, `crates/son-windows`):**
   - `son-memory/src/vector.rs`: Add per-collection cached `NormalizedSlabIndex` (pre-normalized `Vec<f32>` packed contiguously + metadata cache kept coherent on every write/delete), pre-normalize query vector once (`cos(q, d) = dot(q_hat, d_hat)` — no per-row sqrt or LE byte conversion!), 8-way unrolled accumulation + `rayon::par_chunks` parallel top-k scan for `>= 256` docs (zero `unsafe`, preserves `unsafe_code = "forbid"`!).
   - `son-memory/src/structured.rs`: Add composite index `idx_facts_active_rank ON facts (excluded, confirmation_status, category, pinned DESC, decay_score DESC, id DESC)` and `idx_facts_active_all ON facts (excluded, confirmation_status, pinned DESC, decay_score DESC, id DESC)` to eliminate `18.5 ms` 100k table sorts.
   - `son-vision/src/verifier.rs`: Direct slice iteration over `before.as_raw()` / `after.as_raw()` with stride arithmetic instead of `get_pixel(x, y)`.
   - `son-voice/src/stt.rs`: Pass `-t <physical_cores>` (`4..=8`) cleanly to `whisper-cli.exe` on multi-core CPUs.
3. **Python Worker Acceleration (`python/workers/ai_ml_worker`):**
   - Switch `op_score_embeddings` `np.asarray(..., dtype=np.float32)` + `argpartition` top-k (avoids O(N log N) full argsort and halves float conversion bandwidth).
   - Replace `len(cset | sset)` inside `op_rerank_documents` MMR loop with `len_c + len_s - len(cset & sset)`.
   - Add CPU/CUDA/device telemetry helper cleanly so Python workers accurately report CPU execution and avoid blind GPU imports.
4. **WPF GPU Rendering & Virtualization (`SON.Desktop`):**
   - Replace broken `<ScrollViewer><ItemsControl>` pattern in `ChatView.xaml` with a `ListBox` (or `ItemsControl` template containing internal `<ScrollViewer CanContentScroll="True">`) so `VirtualizingStackPanel.VirtualizationMode="Recycling"` genuinely virtualizes message containers.
   - Remove per-item `<DropShadowEffect>` from repeating chat message bubbles (`ChatView.xaml:178`), replacing with crisp crisp-rendered flat/border elevation (zero per-item shader passes!).
   - Enable `<TieredPGO>true</TieredPGO>` in `SON.Desktop.csproj` and avoid unnecessary `Dispatcher.InvokeAsync` work when minimized/disconnected in `MainWindowViewModel`.
