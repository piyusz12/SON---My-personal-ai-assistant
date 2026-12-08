# SON V6.0 Product Requirements (`PRODUCT_REQUIREMENTS.md`)

**Product:** SON — Personal AI Coworker Platform  
**Target Environment:** Windows 11 x64, 16 GB RAM, RTX 4060 8 GB VRAM baseline, Local Ollama + Cloud BYOK.  

---

## Core Functional Requirements
1. **Outcome-First Agent Execution:** Users state outcomes; SON resolves intent, clarifies missing parameters, plans dependency-aware steps, executes authorized actions, verifies results empirically, recovers from recoverable errors, and reports verified outcomes.
2. **Continuous Background Execution:** Closing the UI window must not cancel approved background tasks or routines; users see explicit distinction between Close Window, Hide to Tray, Stop Runtime, and Shutdown Complete.
3. **Structured Personal Context & Side Conversations:** Profile-isolated L1/L2/L3 memory supporting provenance, user confirmation, pinning, topic exclusion, decay scoring, side conversations with independent transcripts, and relevant shared context.
4. **Goals, Milestones & Projects:** First-class Goal & Project workspace linking natural-language goals, agent-suggested vs approved milestones, continuous progress tracking, overdue/blocked alerts, tasks, conversations, documents, and memories.
5. **Safe Computer & Browser Coworker:** Persistent agent browser workspace, DPAPI-backed Credential Broker that fills secrets without exposing them to LLM prompts, UIA Windows control, and transparent OS `IsolationLevel` posture reporting.
6. **Connector SDK & Scoped Trust:** Declarative `ConnectorProvider` SDK with `AskEveryTime`, `AllowSpecificActions`, and `ReadOnly` permission policies, covering existing GitHub/Calendar plus official-API Gmail, Drive, Microsoft 365 (Outlook/Calendar/OneDrive), Slack, and Notion clients.
7. **Dynamic Controlled Skills & Multimodal Artifacts:** Safe proposal -> static analysis -> sandbox test -> approval skill synthesis, `ProviderRouter`-backed multimodal vision/audio/documents, citation-tracked research, and post-creation artifact verification.
8. **Simple Coworker WPF Desktop:** Accessible left navigation (`Home`, `Chat`, `My Work`, `Goals`, `Projects`, `Memory`, `Browser`, `Computer Use`, `Workflows`, `Automations`, `Research`, `Files & Artifacts`, `Connectors`, `Skills`, `Models & Providers`, `Approvals`, `Activity & Audit`, `Security`, `Settings`) preserving SON Obsidian & Porcelain themes.
