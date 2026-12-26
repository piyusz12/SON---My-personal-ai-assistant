# SON V6 — Full Hardware and Software Audit

**Audit Date:** 2026-12-17  
**Repository:** `C:\AI\SON` (branch `rustification`, HEAD `5a32aad`)  
**OS:** Microsoft Windows 11 Home Single Language (`10.0.26300`, Build `26300`)

---

## 1. Host Hardware Inventory

| Subsystem | Observed Hardware / Driver | Key Specifications & Notes |
|---|---|---|
| **CPU** | AMD Ryzen 7 7840HS w/ Radeon 780M Graphics | `8` physical cores / `16` logical threads, `3801 MHz` base clock, Zen 4 (`AVX2`, `FMA`, `AVX-512` microarchitecture) |
| **Dedicated GPU** | NVIDIA GeForce RTX 4060 Laptop GPU | WDDM Driver `32.0.16.2147` (`621.47`), CUDA UMD/Reported `13.5`, Compute Capability `8.9`, PCI `0000:01:00.0`, `8188 MiB` VRAM, Default Power Limit `80.00 W` (Boost ceiling `118.60–120.00 W`), Idle `41.0–44.2°C`, `~7.4–8.1 W` |
| **Integrated GPU** | AMD Radeon(TM) Graphics (`0x15BF` / 780M) | Driver `32.0.32031.5009` (`Advanced Micro Devices, Inc.`), Active in Device Manager (`Status=OK`) |
| **Neural Accelerator** | AMD NPU Compute Accelerator Device | Driver `32.0.20102.4480` (`AMD`), `Status=OK`; not CUDA-compatible |
| **System Memory** | `16,030,588 KB` (~`15.29 GiB`) physical RAM | `6,200,212 KB` (`~5.91 GiB`) free under active desktop + live SON baseline (~`61%` utilized) |
| **Storage** | WD PC SN560 `SDDPNQE-1T00-2006` (1 TB NVMe SSD) | `HealthStatus=Healthy`, `C:` `~262.8 GiB` free / `~689.9 GiB` used; `16 MiB` sequential write `2,549.9 MB/s`, cached read `2,831.7 MB/s` |
| **Power & Cooling** | Windows Power Plan: `Balanced` (`381b4222-f694-41f0-9685-ff5bb260df2e`) | AC connected (`BatteryStatus=2`, `100%`). No HP OMEN Gaming Hub app/package installed. |
| **DirectML Runtime** | `C:\Windows\System32\DirectML.dll` | Present (`9,999.3 KB`), not currently bound to any SON neural workload |

### Standalone CUDA Toolkit & cuDNN Check
- `nvcc`: **Not installed** globally (no standalone NVIDIA CUDA Toolkit in `PATH`).
- **Ollama bundled CUDA:** Ollama `0.40.22` bundles `libdirs=ollama,cuda_v13` and directly activates `CUDA0` (`NVIDIA GeForce RTX 4060 Laptop GPU`, `8.0 GiB total / 6.9 GiB available` reported to runner).

---

## 2. Software, Runtime & AI Ecosystem Audit

### A. Ollama Inference Server (`http://localhost:11434`)
- **Version:** `ollama 0.40.22` (running as `ollama.exe` PID `28420`, tray `ollama app.exe` PID `21152`)
- **Server Store Unification:** Verified both `http://localhost:11434/api/tags` and `http://127.0.0.1:11434/api/tags` return the exact same 5-model store:
  - `qwen3.5:4b` (General conversation)
  - `mimo-v2.6:latest` (Coding & agent execution)
  - `Qwen3:8b` (Reasoning & workflow planning)
  - `qwen3-vl:8b` (Vision)
  - `nomic-embed-text:latest` (Embeddings)
- **Active Server Env & Discovery Log (`%LOCALAPPDATA%\Ollama\server-1.log`):**
  - `OLLAMA_HOST=http://0.0.0.0:11434`
  - `OLLAMA_MAX_LOADED_MODELS=1`
  - `OLLAMA_KEEP_ALIVE=5m0s`
  - `OLLAMA_FLASH_ATTENTION=false`
  - `OLLAMA_KV_CACHE_TYPE=""` (`f16` default)
  - `OLLAMA_IGPU_ENABLE=""` -> Ollama explicitly logs: `dropping integrated GPU; to enable, set OLLAMA_IGPU_ENABLE=1` (`Vulkan1 AMD Radeon(TM) Graphics` excluded), routing 100% of compatible layers to `CUDA0` RTX 4060!
  - Ollama automatically computes `vram-based default context: total_vram="8.0 GiB" default_num_ctx=4096`.

### B. Rust Toolchain & Backend (`son-backend.exe`)
- **Compiler:** `rustc 1.100.1 (20ddd0171 2026-11-25)` (`x86_64-pc-windows-msvc`, LLVM `23.1.5`)
- **Live Running Process Telemetry (Pre-optimization):**
  - `son-backend.exe` (PID `32740`): `14.0 MB` WS / `39.2 MB` Private Memory, open TCP connection `[::1]:54846 -> [::1]:11434`.
- **Workspace Lints:** `unsafe_code = "forbid"` in `Cargo.toml`, preventing raw unsafe intrinsics unless isolated; `rayon 1.12.0` is already present in `Cargo.lock`!

### C. Python Worker Runtime (`C:\AI\SON\python\.venv`)
- **Interpreter:** `Python 3.14.3` (MSC v.1944 64-bit AMD64)
- **Installed AI/Doc Packages:** `numpy 2.5.5`, `scikit-learn 1.9.1`, `pypdf 5.9.0`, `python-docx 1.2.0`, `openpyxl 3.1.5`.
- **GPU Packages Check:** `torch`, `onnxruntime`, `onnxruntime_gpu`, `faster_whisper`, `ctranslate2`, `PIL`, `cv2` are **NOT installed**. Python workers (`ai_ml_worker`, `document_worker`) are lightweight CPU/numpy statistical & Office/PDF subprocesses, while all neural LLM/Vision/Embedding workloads run on RTX 4060 through Ollama in Rust.

### D. .NET 8 / WPF Desktop (`SON.Desktop.exe`)
- **Runtime:** `.NET 8.0.33` (`Microsoft.NETCore.App` & `Microsoft.WindowsDesktop.App`), SDK `8.0.427`.
- **Live Process Telemetry:** `SON.Desktop.exe` (PID `13920`): `43.0 MB` WS / `115.6 MB` Private Memory.
- **WPF Rendering Configuration:** `App.xaml.cs` keeps hardware rendering active unless `RenderCapability.Tier >> 16 == 0` or `UCEERR_RENDERTHREADFAILURE` (`0x88980406`). Windows 11 `WindowBackdropHelper` enables native DWM Acrylic / BlurBehind for `MiniCompanionWindow`.

---

## 3. Initial Code-Level Bottlenecks Identified

1. **`crates/son-memory/src/vector.rs` (Severe linear/mmap scaling drop at 100k vectors):**
   - `query_filtered` scans SQLite BLOB rows sequentially on a single thread via `while let Some(row) = rows.next()?`, decoding `f32::from_le_bytes` and recomputing document vector norms every query (`6.52 ms` at 10k -> **`160.39 ms` at 100k** once 307 MB exceeds `PRAGMA mmap_size = 256 MB`).
   - Fix target: In-memory per-collection normalized contiguous float index (`CollectionVectorIndex`) invalidated on writes + pre-normalized query dot product + 8-way unrolled accumulation + `rayon` parallel top-k scoring on Ryzen 8C/16T (preserving `unsafe_code = "forbid"`).
2. **`crates/son-memory/src/structured.rs` ($O(N)$ `get_facts` table/sort scan):**
   - `get_facts` filters `WHERE excluded = 0 AND confirmation_status != 'rejected' AND category = ?1 ORDER BY pinned DESC, decay_score DESC, id DESC LIMIT ?2` without a matching composite index (`0.18 ms` @ 1k -> `1.75 ms` @ 10k -> **`18.54 ms` @ 100k**).
   - Fix target: Composite covering indexes for filtered/unfiltered `get_facts` queries.
3. **`crates/son-models/src/ollama.rs` & `resource_manager.rs` (Streaming DOM allocations, missing `keep_alive` control, slow offline probe):**
   - `chat_stream` allocates a `String` and full `serde_json::Value` AST per NDJSON chunk and shifts `Vec<u8>` on every TCP packet (`buf.drain(..cursor)`), omits `keep_alive` in `chat`/`chat_stream`/`embed` (defaulting Ollama server to `5m` even for `nomic-embed-text:latest` or ignoring `config.models.keep_alive`), and `is_healthy` uses a `900 ms` timeout (`612 ms` when offline, inflating `ipc_named_pipe_hardware_telemetry` mean latency to `12.57 ms` vs `0.27 ms` median).
   - `Ollama` switch between `qwen3-vl:8b` (`7,774 MiB` VRAM used, only `183 MiB` free at `ctx=2048`) and 9B `mimo-v2.6` (`7,245 MiB` used, `712 MiB` free) leaves almost zero VRAM margin during overlapping transitions if prior models linger in VRAM.
4. **`crates/son-vision/src/verifier.rs` & `crates/son-windows/src/input.rs`:**
   - `compute_image_delta` uses bounds-checked `before.get_pixel(x, y)` inside nested loops instead of direct raw RGB buffer slices.
5. **`crates/son-voice/src/stt.rs`:**
   - `whisper-cli.exe` invocation omits `-t <physical_cores>` thread sizing tuned for 8C/16T Ryzen.
6. **`python/workers/ai_ml_worker/operations/ml_ops.py`:**
   - `op_score_embeddings` allocates `np.float64` (2× memory bandwidth vs `float32` on native embeddings, causing `270.61 ms` p95 tail on 1,500 × 768 lists); `op_rerank_documents` recomputes set union `len(cset | sset)` inside its $O(k^2 N)$ inner loop instead of `len_c + len_s - len(cset & sset)`.
7. **`SON.Desktop/Views/ChatView.xaml` (Virtualization bypassed + per-bubble `DropShadowEffect`):**
   - An outer `<ScrollViewer>` wraps `<ItemsControl>` (`ChatView.xaml:155–166`), measuring children with infinite height and **silently disabling `VirtualizingStackPanel` recycling** for long conversations.
   - Line `178` applies `<DropShadowEffect>` to every user message bubble in the scrolling list, triggering per-item off-screen shader/software composition passes during scroll and streaming.
8. **`SON.Desktop/ViewModels/MainWindowViewModel.cs`:**
   - `StartShellContextPolling` dispatches `Application.Current.Dispatcher.InvokeAsync(...)` on every polling interval even when disconnected or idle.
