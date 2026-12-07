# SON V5.0 Onboarding Experience

Implemented via `OnboardingViewModel`, `OnboardingView.xaml`, `OnboardingState`, and `onboarding.*` IPC actions.

## Guided 8-Step Flow
1. **Welcome**: Explains local-first architecture and DPAPI protection.
2. **Name Your Assistant**: Sets owner display name, assistant name (`Friday`, `Nova`, `Jarvis`, etc.), aliases, and greeting.
3. **Personality & Style**: Chooses preset (`friendly`, `professional`, `concise`, `analytical`, `creative`, `technical`, `supportive`).
4. **Intelligence Mode & Provider**: Selects `local_only`, `hybrid`, or `cloud_powered` and optionally saves a DPAPI provider API key (cleared from UI state immediately after persistence).
5. **Work Context & Favorite Apps**: Captures common apps and primary project context.
6. **Privacy & Memory Consent**: Configures `memory_enabled`, `confirm_before_cloud`, and `redact_sensitive_context`.
7. **Default Agent Mode & Voice**: Sets initial `AgentMode` and voice toggle.
8. **Summary & Launch**: Reviews choices and launches `HomeView`.

Users can **Skip For Now**, resume cleanly at their saved `current_step`, or re-run the wizard anytime from the sidebar (`Setup Wizard`).
