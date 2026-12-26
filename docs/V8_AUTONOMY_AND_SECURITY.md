# SON V8.0 — Autonomy Levels (0–4), Proactive Limits & Security

**Date:** 2026-12-26  
**Modules:** `crates/son-core/src/coworker_v8.rs`, `crates/son-automation/src/autonomy.rs`, `crates/son-security/`

## 1. Unified Autonomy Hierarchy (`AutonomyLevel`)

| Level | Enum | Mutating Actions | Read-Only Observation |
|---:|---|---|---|
| `0` | `Level0ObserveOnly` | Denied (approval required) | Allowed |
| `1` | `Level1PlanAndRecommend` | Denied (plans/recommends only) | Allowed |
| `2` | `Level2ReversibleLocal` | Low-risk reversible local allowed; medium gated | Allowed |
| `3` | `Level3ApprovedMultiStep` | Low allowed; approved multi-step medium allowed | Allowed |
| `4` | `Level4ConfiguredRecurring` | Non-high-impact allowed **only** when `is_configured_recurring == true` | Allowed |

*Default project autonomy level:* **`Level 1 — Plan & Recommend`**.

## 2. Hard Invariants

1. **High-Impact Confirmation Gate:** `is_high_impact_action` (`delete_path`, `git_push`, `power_control`, `confirm_whatsapp_draft`, `create_whatsapp_draft`, `send_email`, `publish_artifact`, `upload_file`, `purchase_item`, `browser.upload`, `browser.download`, raw shells, and substrings `send_message`, `delete_`, `publish`, `purchase`, `upload_confidential`) **always** requires explicit human approval even at Level 4.
2. **Monotonic Non-Escalation:** `validate_autonomy_change(current, requested, initiated_by_agent=true)` returns `Err` whenever `requested > current`. The agent can downgrade its own autonomy or request approval, never raise it.
3. **Read-Only Proactive Assistance:** `build_proactive_digest` only reads overdue goals/milestones and unfinished/blocked tasks from the user's own SQLite DB. Honors `enabled`, overnight-wrapping `quiet_hours_enabled` (`is_quiet_hour(hour, start, end)`), and `max_items_per_digest`. Never monitors arbitrary files/websites/accounts and never executes actions when triggered.
4. **Untrusted Content & Secret Protection:** Existing `son_security::wrap_untrusted_content`, `PROHIBITED_ROUTINE_TOOLS`, DPAPI vaults, fail-closed Named Pipe token handshake, and V7 global Kill Switch remain intact and authoritative.
5. **No Silent Cloud Fallback:** `select_installed_model_for_role` searches only installed local models; missing roles return `None`.
