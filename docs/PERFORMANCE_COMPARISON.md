# SON V3 — Performance Comparison & Measurements

Observed release-mode measurements on target workstation (`Windows 11 x64`, `AMD Ryzen 7 7840HS`, `NVIDIA RTX 4060 Laptop GPU 8 GB VRAM`, `16 GB RAM`, local `Ollama` online at `http://localhost:11434`):

| Benchmark / Metric | Observed Rust Value | Notes |
|---|---:|---|
| Release binary size (`target/release/son-backend.exe`) | **19,210,240 bytes (~18.3 MiB)** | Single self-contained native binary |
| `--check-config` execution time | **682.49 ms** | Cold process startup + TOML/JSON validation |
| `--health` execution time | **118.03 ms** | Full `SonOrchestrator` bootstrap + live Ollama probe + shutdown |
| `--prompt "system info"` end-to-end | **392.08 ms** | CLI -> `HostAgent` -> `IntentRouter` fast-path -> `sysinfo` + `NVML` GPU telemetry |
| Windows Named Pipe ping roundtrip (`son-ipc` test) | **< 150 ms (incl. pipe server boot in test)** | Native async `tokio::net::windows::named_pipe` |
| Python interpreter dependency on desktop startup | **None (0 ms / 0 MB)** | WPF spawns `son-backend.exe` directly |

*(All timings recorded directly from live `Measure-Command` invocations against `target\release\son-backend.exe`.)*
