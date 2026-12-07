# SON V5.0 Polyglot & Plugin Architecture

SON V5.0 builds directly on the verified V4.7 polyglot architecture (`son-python-runtime` + `python/`):
- **Rust Core (`crates/`)**: Owns orchestration, multi-profile isolation, security policy, HMAC approvals, DPAPI secrets, AI provider routing, OAuth connectors, workflow state machines, and IPC servers.
- **Python AI/ML Runtime (`python/`, `son-python-runtime`)**: Managed `uv` + CPython 3.14 worker runtime enclosed in Win32 `WinJobObject` sandboxes for optional document ingestion and ML utilities (`document_worker`, `ai_ml_worker`, `template_worker`). Exposed strictly through `DefensiveToolRegistry` (`py.*`) and managed in `ModelsView` + `WorkflowEngine`.
- **C# .NET 8 WPF (`SON.Desktop/`)**: Native Fluent Windows desktop shell, Onboarding Wizard, Profile/Provider/Connector/Privacy/Skills UIs, Named Pipe IPC client.

In V5, extension points include both:
1. Declarative `SKILL.md` skills (`SkillsManager`), and
2. Sandboxed Python extension workers (`PythonRuntimeManager`) and MCP stdio/HTTP servers (`MCPManager`).
