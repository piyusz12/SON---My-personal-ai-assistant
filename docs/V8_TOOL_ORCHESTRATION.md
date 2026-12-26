# SON V8.0 — Unified Tool & Skill Orchestration

**Date:** 2026-12-26  
**Modules:** `crates/son-tools/src/registry.rs`, `crates/son-tools/src/lib.rs`, `crates/son-core/src/skills.rs`

## 1. Backward-Compatible `ToolCapabilityDescriptor`

Rather than breaking existing `ToolDefinition` constructors across 22 workspace crates, `ToolDefinition::to_capability_descriptor()` and `DefensiveToolRegistry::list_capability_descriptors()` project every registered tool (native, browser, Windows UI, filesystem, terminal, Git, Docker, VS Code, web, memory, vision, automation, Python sandbox, MCP) into a uniform V8 descriptor containing:

- `name`, `description`, `category`, `enabled`, `is_mcp`
- `input_schema` (derived from `to_ollama_schema()`)
- `output_schema` (`{ success: boolean, output: string, error: string|null }`)
- `permissions` (category capability tag + `"explicit_user_approval"` when gated)
- `risk_tier` (`Low` / `Medium` / `High`)
- `timeout_seconds`
- `supports_cancellation`
- `idempotent`

Exposed over Named Pipe IPC via `project.capabilities`.

## 2. Security Boundaries

- Unregistered tools fail closed with `ToolRegistryError::UnregisteredTool`.
- Schema validation rejects invalid types, missing required arguments, and out-of-enum values before dispatch.
- Arbitrary unrestricted OS shell execution is never exposed; workspace skill manifests still pass `SkillsManager` static analysis and permission checks before activation.
