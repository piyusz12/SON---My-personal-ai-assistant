# SON Python AI/ML & Document Extension Workers (`V4.7`)

This directory contains SON's optional, isolated Python extension runtime and worker SDK.
Rust (`son-backend.exe`) remains the sole system authority; Python workers start strictly on demand over length-prefixed stdin/stdout JSON IPC (`v1.0`) inside Windows Job Object containment.

## Quick Setup (Managed `uv` Runtime)

```powershell
# Core base runtime + Document + AI/ML workers + dev checks (ruff/pytest)
.\scripts\setup_runtime.ps1 -Extras doc,ml,dev

# Validate environment, lint, and tests
.\scripts\validate_runtime.ps1
```

## Creating a New Worker

```powershell
uv run python scripts/create_worker.py my_custom_worker --description "Custom data pipeline"
```

See [docs/SON_V4_7_WORKER_SDK.md](file:///C:/AI/SON/docs/SON_V4_7_WORKER_SDK.md) for the full SDK guide.
