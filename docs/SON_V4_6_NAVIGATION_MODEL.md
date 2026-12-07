# SON V4.6 — Navigation Model

## Grouped Sidebar Destinations (`NavigationPage`)

| Group | Workspace | Enum Value | Shortcut | Backing ViewModel |
|---|---|---|---|---|
| **Primary** | Home | `Home` | `Ctrl+1` | `HomeViewModel` |
| **Primary** | Chat | `Chat` | `Ctrl+2` | `ChatViewModel` |
| **Primary** | Voice | `Voice` | `Ctrl+3` | `VoiceViewModel` |
| **Primary** | Memory | `Memory` | `Ctrl+4` | `MemoryViewModel` |
| **Automation** | Workflows | `Workflows` | `Ctrl+5` | `WorkflowViewModel` |
| **Automation** | Computer Use | `ComputerUse` | `Ctrl+6` | `ComputerUseViewModel` |
| **Automation** | Browser Sessions | `BrowserSessions` | `Ctrl+7` | `BrowserSessionsViewModel` |
| **Automation** | Automation Center | `Automation` | `Ctrl+8` | `AutomationViewModel` |
| **System** | Vision | `Vision` | `Ctrl+9` | `VisionViewModel` |
| **System** | System Health | `SystemHealth` | — | `SystemHealthViewModel` |
| **System** | Activity & Audit | `ActivityAndAudit` | — | `ActivityAndAuditViewModel` |
| **Preferences** | Settings | `Settings` | `Ctrl+,` | `SettingsViewModel` |
| **Preferences** | Models | `Models` | — | `ModelsViewModel` |
| **Preferences** | Security | `Security` | `Ctrl+0` | `SecurityViewModel` |

*Auxiliary tools (`Files`, `Code`, `Tasks`) remain registered in DI and reachable via `Ctrl+K` Command Palette without cluttering the primary navigation rail.*

---

## Global Keyboard Shortcuts

- `Ctrl+K`: Open/close Global Command Palette
- `Ctrl+B`: Expand/collapse Left Navigation Sidebar
- `Ctrl+J`: Show/hide Right Contextual Inspector
- `Ctrl+M`: Enter floating Mini Companion mode
- `Ctrl+1` – `Ctrl+9`, `Ctrl+0`, `Ctrl+,`: Direct workspace switching
- `F5`: Reconnect Named Pipe IPC
- `Escape`: Dismiss active modal (Confirmation Dialog -> Command Palette -> Notification Drawer -> Privacy Popover)
