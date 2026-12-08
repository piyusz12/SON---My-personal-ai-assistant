//! Honest OS & Sandbox Isolation Posture Reporting (`son-windows::isolation`).
//!
//! SON distinguishes logical workspace jails, Win32 kernel Job Object process-tree
//! containment, isolated persistent Chromium profiles, and remote microVMs so operators
//! and UI badges never misrepresent containment guarantees.

use serde::{Deserialize, Serialize};

/// Concrete containment tier protecting an execution boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationLevel {
    LogicalWorkspaceJail,
    ProcessJobContainment,
    DedicatedPersistentBrowserProfile,
    EphemeralMicroVm,
}

impl IsolationLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LogicalWorkspaceJail => "logical_workspace_jail",
            Self::ProcessJobContainment => "process_job_containment",
            Self::DedicatedPersistentBrowserProfile => "dedicated_persistent_browser_profile",
            Self::EphemeralMicroVm => "ephemeral_micro_vm",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::LogicalWorkspaceJail => "Workspace Jail (Logical)",
            Self::ProcessJobContainment => "Windows Job Object",
            Self::DedicatedPersistentBrowserProfile => "Isolated Browser + Job Object",
            Self::EphemeralMicroVm => "Ephemeral Cloud MicroVM",
        }
    }
}

/// Transparent runtime posture describing enforced controls and known OS boundaries.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IsolationPostureReport {
    pub subsystem: String,
    pub level: IsolationLevel,
    pub kill_on_job_close: bool,
    pub memory_limit_mb: Option<u64>,
    pub active_process_limit: Option<u32>,
    pub filesystem_jailed: bool,
    pub network_policy_enforced: bool,
    pub limitations: Vec<String>,
}

/// Construct an honest `IsolationPostureReport` for a given SON subsystem.
pub fn describe_isolation_posture(subsystem: &str, level: IsolationLevel) -> IsolationPostureReport {
    match level {
        IsolationLevel::LogicalWorkspaceJail => IsolationPostureReport {
            subsystem: subsystem.to_string(),
            level,
            kill_on_job_close: false,
            memory_limit_mb: None,
            active_process_limit: None,
            filesystem_jailed: true,
            network_policy_enforced: false,
            limitations: vec![
                "Logical canonical path check only; does not provide kernel/hypervisor VM isolation."
                    .to_string(),
            ],
        },
        IsolationLevel::ProcessJobContainment => IsolationPostureReport {
            subsystem: subsystem.to_string(),
            level,
            kill_on_job_close: true,
            memory_limit_mb: Some(1024),
            active_process_limit: Some(4),
            filesystem_jailed: true,
            network_policy_enforced: false,
            limitations: vec![
                "Win32 Job Object enforces memory/process/kill-on-close limits; OS user-level filesystem ACLs still apply."
                    .to_string(),
            ],
        },
        IsolationLevel::DedicatedPersistentBrowserProfile => IsolationPostureReport {
            subsystem: subsystem.to_string(),
            level,
            kill_on_job_close: true,
            memory_limit_mb: Some(2048),
            active_process_limit: None,
            filesystem_jailed: true,
            network_policy_enforced: true,
            limitations: vec![
                "Chromium runs under an isolated SON user-data-dir + WinJobObject + CDP SSRF Fetch hook (never imports personal browser cookies); OS user-level filesystem ACLs still apply."
                    .to_string(),
            ],
        },
        IsolationLevel::EphemeralMicroVm => IsolationPostureReport {
            subsystem: subsystem.to_string(),
            level,
            kill_on_job_close: true,
            memory_limit_mb: None,
            active_process_limit: None,
            filesystem_jailed: true,
            network_policy_enforced: true,
            limitations: vec![
                "Remote E2B cloud microVM sandbox; data leaves the local machine only under active privacy approval."
                    .to_string(),
            ],
        },
    }
}
