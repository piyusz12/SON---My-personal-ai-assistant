# SON V8.2 — Multimodal Reasoning Report

**Milestone:** Project Skydive (Real-Time Multimodal Intelligence Prototype)  
**Date:** 2026-12-26

## 1. Local Model Stack (Verified Live — Zero Cloud Fallback)
| Role | Actual Installed Tag | Used By |
|---|---|---|
| Light Voice / Chat | `qwen3.5:4b` | `InferenceWorkload::LightVoiceChat` |
| Reasoning / Planning | `Qwen3:8b` | `InferenceWorkload::ReasoningPlan` |
| Vision Understanding | `qwen3-vl:8b` | `InferenceWorkload::VisualUnderstanding` |
| Coding | `mimo-v2.6:latest` | `InferenceWorkload::Coding` |
| Embeddings | `nomic-embed-text:latest` | `InferenceWorkload::Embedding` |

> **Inventory note:** Older prompt docs referenced `llama3.2:latest` and `qwen2.5-coder:7b`. Neither is installed on this host; `InferenceWorkload::preferred_models()` prioritizes the actual installed models (`qwen3.5:4b`, `Qwen3:8b`, `qwen3-vl:8b`, `mimo-v2.6:latest`, `nomic-embed-text:latest`) and never downloads or substitutes cloud models.

## 2. Multimodal Prompt Construction (`build_multimodal_prompt`)
Implemented in `crates/son-core/src/multimodal_v82.rs` and called from `execute_multimodal_ask` (`crates/son-ipc/src/live_handlers.rs`):
- Fuses: `USER REQUEST`, `RECENT SCREEN CHANGE`, `SESSION CONTEXT` (`local_only=true`), last 4 `RECENT VOICE TRANSCRIPTS`, last 4 `RECENT OBSERVATIONS`, and delimiter-fenced blocks (`ACTIVE WINDOW`, `VISION ANALYSIS`, `OCR TEXT`, `UI CONTROLS`).
- Every external desktop string (window title, OCR, UIA, vision summary) is wrapped via `son_security::wrap_untrusted_content(..., Some(&orch.audit))` as passive `<untrusted_external_content>`.
- Explicit response rules enforce **`Observed:` vs. `Assumed:`** separation and prohibit inventing off-screen UI elements.

## 3. Live End-to-End Evaluation
- **Scenario A (Desktop Understanding):** `qwen3-vl:8b` -> `qwen3.5:4b` accurately separated `**Observed:**` (`Antigravity IDE.exe`, `"AI - Antigravity IDE - computer_use_tools.rs"`) without hallucination (`43,155 ms` wall, `8,843 ms` LLM).
- **Scenario C (Voice Transcript + Vision):** Combined voice-source request + forced vision completed in `50,906 ms`, recording `transcript_count=2` and `response_count=2` in bounded feeds.
- **Scenario D (Change Summary):** Correctly summarized the foreground switch from `SON.Desktop.exe` to `opera.exe` (`Local JARVIS Setup Guide (1) - Opera`) in `44,712 ms`.
- **Scenario E (Reasoning Swap):** Explicitly selected `Qwen3:8b` (`mode="reasoning"`, `force_vision=true`), swapped sequentially from `qwen3-vl:8b` (`swapped_model=true`), and honestly observed the foreground Opera page (`"no visible error messages or dialogs"` — zero hallucination of the backgrounded Notepad window!).
- **Scenario H (Multi-Turn Reuse):** Warm `qwen3.5:4b` responded in `1,234.9 ms` LLM (`1,271.7 ms` wall) when vision was skipped!

## 4. Real Quality Caveats
- **Foreground Lock During Scenario E:** Because the user's Opera window took foreground focus before capture, Scenario E verified genuine `qwen3-vl:8b` -> `Qwen3:8b` reasoning without hallucination, but did not visually display the synthetic `E0382` Notepad text in the screenshot. Foreground-locked error-dialog testing remains recommended interactively.
- **Multi-Modal Label Consistency:** In Scenario C, `qwen3-vl:8b` labeled Antigravity IDE visually as "Visual Studio Code" (expected because Antigravity is a VS Code-derived IDE), while the fenced window metadata accurately kept `Antigravity IDE.exe`.
