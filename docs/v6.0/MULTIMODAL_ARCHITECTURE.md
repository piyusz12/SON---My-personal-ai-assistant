# SON V6.0 Multimodal & Vision Architecture

## Provider-Routed Vision (`son-vision` + `son-core`)

`VisionManager` ([manager.rs](file:///C:/AI/SON/crates/son-vision/src/manager.rs)) now accepts a `VisionRouteHook` configured during `SonOrchestrator::bootstrap_with_runtime`:
- Routes image/screenshot analysis through the active profile's `ProviderRouter` (`TaskRole::Vision`) rather than hardwiring `OllamaClient`.
- Enforces active profile `OperatingMode` (`LocalOnly` / `CloudPowered` / `Hybrid`) and `PrivacySettings` (`allow_cloud_images` / `confirm_before_cloud`) before any pixels leave the local device.
- Preserves direct local Ollama Vision fallback + WinRT OCR SHA-256 LRU cache and untrusted-content wrapping (`wrap_untrusted_content`) on OCR and model outputs.
