# SON V4.6 — Chat & Conversation Experience

## Conversation Management (`ChatViewModel` + `ChatView.xaml`)
- **History Rail (`240 px`):** Real-time search box (`ConversationSearchQuery`), `+ New` conversation button creating isolated `ConversationThread` IDs (`conv_...`) sent directly via `chat_send`, timestamped previews, inline `Rename`, and `Delete` guarded by `IConfirmationService`.
- **Persistence:** Threads persist cleanly in `%LOCALAPPDATA%\SON\data\conversations.json` (capped at 40 most recent threads) preserving context across desktop restarts.

## Message & Code Rendering (`ChatMessage.cs`)
- Distinguishes Operator prompt cards (`UserBubbleBgBrush`) from SON Assistant cards (`SectionCard`).
- Fenced Markdown code blocks (`` ```language ... ``` ``) parse into dedicated `ChatContentSegment` cards with language label, monospace rendering (`Cascadia Mono` / `Consolas`), and a one-click `Copy code` control.
- Full-message `Copy` remains accessible on every turn.

## Composer & Assistant Activity States
- Multiline composer (`Enter` sends, `Shift+Enter` inserts newline, explicit `Stop Generating` cancels via `CancellationTokenSource`, live model selector synced with `model_list` / `model_set`).
- Real turn lifecycle indicators: `Retrieving memory & thinking...` -> `Executed tool(s) & verified` / `Waiting for approval` / `Completed (N ms)` / `Cancelled` / `Failed`.
- Tool transparency cards display `ToolName`, color-and-text `RiskTier`, `Succeeded` / `Failed` status, and safe output without exposing `SON_IPC_TOKEN` or system prompts.
- Attachments remain intentionally absent from Chat because `chat_send` accepts text prompts only; image inspection stays routed through the dedicated Vision workspace.
