# Milestone 7 — Goals, Monitoring, Skills, Multimodal & Privacy Milestones (`M7`, `M8`, `M9`)

**Status:** Complete & Verified  
**Crates:** `son-core`, `son-vision`, `son-tools`, `son-ipc`

## Delivered Capabilities

1. **Controlled Dynamic Skills (`son-core::skills`)**
   - `SkillProposal`, `analyze_skill_proposal`, `.staged/` approval gating, and enforceable `check_tool_permission` scopes (`KNOWN_SKILL_PERMISSIONS`).
   - IPC endpoints: `skill.propose_and_validate`, `skill.check_permission`.

2. **Provider-Routed Multimodal Vision (`son-vision` + `son-core`)**
   - Added `VisionRouteHook` and bound it inside `SonOrchestrator` to `ProviderRouter::execute(TaskRole::Vision, ...)`, honoring per-profile `OperatingMode` and privacy settings.

3. **Structured Research Citations & Artifact Verification (`son-tools::web`, `son-core::research`)**
   - Added `ResearchCitation` and `VerifiedResearchFinding` models.
   - Added `verify_generated_artifact` validating non-empty size and format headers (`%PDF-`/`%%EOF`, ZIP/OpenXML `PK\x03\x04`, PNG, JPEG, UTF-8 JSON, text) plus `research.verify_artifact` and `monitoring.summary` IPC endpoints.

## Verification

- Verified via `cargo test -p son-vision -p son-tools -p son-core -p son-ipc -j 2 -- --test-threads=1` and strict `cargo clippy -- -D warnings`.
