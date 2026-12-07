# SON V5.0 Desktop UX Architecture

Preserves SON V4.6's native .NET 8 WPF Fluent 2 dark/light design token system (`Themes/Tokens.{Dark,Light}.xaml`, `Controls.xaml`, `Geometries.xaml`) while replacing fixed single-user identity chrome with live multi-profile V5 workspaces.

## Shell & Workspaces (`SON.Desktop`)
- **Dynamic Identity Branding**: Sidebar header and window title reflect `{Binding ActiveAssistantName}` / `{Binding ActiveUser}` / `{Binding ActiveOperatingModeBadge}` (`Local Only`, `Hybrid`, `Cloud`).
- **First-Run Onboarding Trigger**: When `ProfileRecord.Onboarding` has neither `completed` nor `skipped`, `MainWindowViewModel.InitializeAsync` navigates directly to `NavigationPage.Onboarding`.
- **New Personalization Workspaces**:
  - `OnboardingView` (Setup Wizard)
  - `AssistantIdentityView` (Profile switcher, creator, rename, aliases, preset, formality, response length)
  - `ProvidersView` (Ollama / Local OpenAI / OpenAI / Anthropic / Gemini config, DPAPI keys, health probe, task routing, usage ledger)
  - `ConnectorsView` (GitHub & Google Calendar OAuth PKCE, tokens, read-only permissions, test, disconnect)
  - `SkillsView` (Enable/disable skills, install declarative `SKILL.md` skills, delete profile skills)
  - `PrivacyPermissionsView` (Operating mode, consent flags, PII redaction toggle, non-secret profile JSON export)
- **Enhanced Core Views**:
  - `HomeView`: Time-aware personalized greeting + active operating mode indicator.
  - `ChatView`: Header `AgentMode` selector (`ask`, `research`, `task`, `computer_use`, `automation`, `developer`), active assistant sender badge, provider/cost metadata pills, and inline `CloudPrivacyConfirmation` consent card.
  - `MemoryView`: Fact editor (`Save Edit`), `Clear Category`, and `Remember Facts` persistence toggle.
