# SON V5.0 Skills & Extensibility

Implemented in [`crates/son-core/src/skills.rs`](../crates/son-core/src/skills.rs) (`SkillsManager`) and managed through `SkillsView` / `skill.*` IPC actions.

## Skill Formats & Scopes
- **Workspace Skills (`skills/`)**: Shared platform manifests loaded with read-only source protection.
- **Profile Skills (`profiles/{profile_id}/skills/`)**: User-installed declarative packages (`<skill_id>/SKILL.md` with YAML frontmatter for `name`, `description`, `triggers`, `permissions`, plus markdown instructions).
- **Per-Profile Enable/Disable State**: Persisted in `profiles/{profile_id}/skills/disabled_skills.json`.
- **Safe Activation**: Enabled skills matching triggers (or trigger-free skills) inject bounded `[Skill: <name>]` context into Layer 4 of `PromptBuilder`. No skill can weaken `SecurityPolicyEngine`, bypass approvals, or write outside allowed paths.
- **Validation**: `validate_skill_id` enforces `1..64` ASCII alphanumeric/`-`/`_` characters, blocking path traversal.
