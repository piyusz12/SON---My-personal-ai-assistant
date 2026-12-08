# SON V6.0 Data Privacy, Isolation & Retention

## Per-Profile Boundaries

1. **Physical Isolation**: Each user profile lives under `profiles/{profile_id}/` containing separate `son_structured.db`, `son_vectors.db`, `history.jsonl`, `credentials.dpapi`, `providers.json`, `connectors.json`, `workflows/son_workflows.db`, `routines/son_automations.db`, and `skills/`.
2. **Memory Retention & Suppression**: Memory entries carry explicit provenance (`origin`), `confirmation_status`, `sensitivity`, `pinned`, `excluded`, `decay_score`, and optional `expires_at` enforced via `apply_decay_and_prune_expired`.
3. **Credential Hygiene**: Browser logins, AI provider keys, and OAuth tokens stay strictly inside Windows DPAPI vaults (`CryptProtectData`), redacted before logging, and withheld from LLM contexts.
