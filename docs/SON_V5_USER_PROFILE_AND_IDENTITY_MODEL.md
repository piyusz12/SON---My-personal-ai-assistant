# SON V5.0 User Profile & Identity Model

Implemented in [`crates/son-profiles`](../crates/son-profiles/src/lib.rs).

## Immutable vs Mutable Identifiers
- **Immutable**: `profile_id` (`prof_*`) and `owner_id` (`usr_*`). Directory paths (`profiles/{profile_id}/`), SQLite DBs, and DPAPI entropy (`son-v5-vault:{profile_id}`) bind strictly to immutable IDs.
- **Mutable**: `owner_display_name`, `identity.name`, `identity.aliases`, `identity.avatar`, `identity.greeting`, `personality` (`PersonalityPreset` + `custom_instructions`), `communication` (`ResponseLength`, `FormalityLevel`, `technical_depth`, `preferred_language`), and `voice` preferences.
- Renaming `"Friday"` -> `"Friday Prime"` updates prompts and IPC headers immediately without altering database folders, credentials, or workflow IDs.

## Isolated Profile Storage Tree
Each profile resides under `<root_dir>/profiles/{profile_id}/`:
- `profile.json`
- `credentials.dpapi` (DPAPI encrypted secret store with profile-scoped entropy)
- `providers/providers.json` & `providers/usage_ledger.json`
- `connectors/connectors.json`
- `memory/` (`history.jsonl`, `son_structured.db`, `son_vectors.db`)
- `skills/` & `skills/disabled_skills.json`
- `workflows/`, `routines/`, `conversations/`, `exports/`, `logs/`

## Layered Prompt Architecture (`PromptBuilder`)
Prompts assemble strictly in 5 priority layers:
1. Platform policies (`V5_PLATFORM_POLICY`)
2. Security & authority invariants (user personality cannot override `SecurityPolicyEngine`)
3. Active Assistant Identity, Personality Preset, and Communication Style
4. Profile memory facts/semantic hits & matching enabled skills (omitted when `privacy.memory_enabled = false`)
5. Untrusted external content isolation notice (`<untrusted_external_content>`)
