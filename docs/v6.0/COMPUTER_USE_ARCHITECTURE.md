# SON V6.0 Computer-Use & OS Isolation Architecture

## Honest Security Posture (`IsolationLevel` & `IsolationPostureReport`)

`son-windows::isolation` ([isolation.rs](file:///C:/AI/SON/crates/son-windows/src/isolation.rs)) exposes explicit, verifiable containment posture rather than overclaiming hypervisor/VM isolation locally:

| Subsystem | `IsolationLevel` | Enforced Controls | Honest Boundary |
|---|---|---|---|
| `SafeFilesystem` | `LogicalWorkspaceJail` | Canonical root checks, symlink escape rejection | Logical path boundary only; not a kernel/VM sandbox |
| `ControlledShellRunner` | `ProcessJobContainment` | Allowlisted binaries, arg injection rejection, `WinJobObject` (1024 MiB, 4 procs, `KILL_ON_JOB_CLOSE`) | OS user ACLs still apply inside the logged-in desktop session |
| `MCPManager` (stdio) | `ProcessJobContainment` | `env_clear()` sanitized env, `WinJobObject` (512 MiB, 4 procs, `KILL_ON_JOB_CLOSE`) | Subprocess ACLs match user session |
| `BrowserManager` | `DedicatedPersistentBrowserProfile` | Isolated profile dir, no user extensions, SSRF `Fetch` hook, `WinJobObject` (2048 MiB, `KILL_ON_JOB_CLOSE`), DPAPI broker | OS user ACLs still apply; external web payloads wrapped untrusted |
| `E2BSandboxClient` | `EphemeralMicroVm` | Remote cloud microVM execution | Outbound transmission gated on profile privacy & confirmation |
