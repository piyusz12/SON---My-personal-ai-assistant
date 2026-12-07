# SON V4.7 — Deployment, Base vs. Extended Editions & Packaging

## 1. Two Supported Deployment Editions
SON V4.7 introduces clean separation so Python is **100% optional** for core desktop users:

| Edition | Contents | Target Users | Staging Script |
|---|---|---|---|
| **SON V4.7 Base** (`dist\SON-V4.7-Base\`) | `son-backend.exe`, self-contained `.NET 8` `SON.Desktop.exe`, `config/`, `skills/` | Standard Windows desktop users needing native Rust + Ollama + UIA + Browser + Voice + Vision | `.\scripts\package-v4_7-extended.ps1 -Edition Base` |
| **SON V4.7 Extended** (`dist\SON-V4.7-Extended\`) | Everything in Base + `python/` SDK, schemas, manifests, `pyproject.toml`, `uv.lock`, and setup/verification scripts | Users wanting PDF/DOCX extraction and AI/ML evaluation/reranking workers | `.\scripts\package-v4_7-extended.ps1 -Edition Extended` |

## 2. Upgrade, Offline & Uninstall Guarantees
- **V3 Preservation:** Existing `dist\SON-V3-Release\`, `SON-V3-Portable-x64.zip`, and `SON-V3-Setup-x64.exe` remain completely untouched.
- **No Startup Downloads:** Opening `SON.Desktop.exe` never auto-downloads Python packages or triggers blocking setup prompts.
- **No Existing Python Overwrites:** `python\scripts\setup_runtime.ps1` syncs solely inside isolated `python\.venv` using `uv sync --locked` (or `--offline` with cached wheels).
- **User Data Preservation:** Persistent databases, chat history, and settings reside cleanly under `%LOCALAPPDATA%\SON`, independent of staging/upgrade folders.
