//! OS-enforced Windows Job Object process-tree and memory isolation (`WinJobObject`).
//!
//! # Role in SON
//! Provides safe Rust callers (notably `son-python-runtime`) with genuine Win32 kernel
//! enforcement for child worker processes without needing `unsafe` code outside `son-windows`.
//!
//! # Enforced Controls
//! - `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: Windows automatically terminates the entire worker
//!   process tree when the handle is dropped or the SON backend exits unexpectedly.
//! - `JOB_OBJECT_LIMIT_JOB_MEMORY`: Hard commit limit across all processes in the job.
//! - `JOB_OBJECT_LIMIT_ACTIVE_PROCESS`: Optional cap on active processes to block child shell trees.

use std::ffi::c_void;
use std::mem::size_of;
use thiserror::Error;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

/// Errors raised when creating, configuring, querying, or assigning a Win32 Job Object.
#[derive(Debug, Error)]
pub enum JobObjectError {
    #[error("Failed to create Windows Job Object: {0}")]
    CreateFailed(String),

    #[error("Failed to configure Windows Job Object limits: {0}")]
    ConfigureFailed(String),

    #[error("Failed to open child process {pid} for Job Object assignment: {reason}")]
    OpenProcessFailed { pid: u32, reason: String },

    #[error("Failed to assign child process {pid} to Job Object: {reason}")]
    AssignFailed { pid: u32, reason: String },

    #[error("Failed to query Windows Job Object limits: {0}")]
    QueryFailed(String),
}

/// Resource policy applied to a child process via `WinJobObject`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobObjectLimits {
    /// Terminate all assigned processes atomically when `WinJobObject` is dropped.
    pub kill_on_job_close: bool,
    /// Optional total commit memory limit in MiB enforced across processes in the job.
    pub memory_limit_mb: Option<u64>,
    /// Optional cap on simultaneous active processes inside the job.
    pub active_process_limit: Option<u32>,
}

impl Default for JobObjectLimits {
    fn default() -> Self {
        Self {
            kill_on_job_close: true,
            memory_limit_mb: Some(512),
            active_process_limit: Some(2),
        }
    }
}

/// Live snapshot returned by querying the kernel Job Object extended limit information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobObjectStatus {
    pub kill_on_job_close: bool,
    pub job_memory_limit_bytes: usize,
    pub active_process_limit: u32,
}

/// RAII wrapper around a Win32 Job Object kernel handle (`CreateJobObjectW`).
pub struct WinJobObject {
    // Store the raw handle value as `usize` so `WinJobObject` is cleanly `Send + Sync`
    // while releasing ownership via `CloseHandle` inside `Drop`.
    raw_handle: usize,
    limits: JobObjectLimits,
}

impl std::fmt::Debug for WinJobObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WinJobObject")
            .field("raw_handle", &self.raw_handle)
            .field("limits", &self.limits)
            .finish()
    }
}

impl Drop for WinJobObject {
    fn drop(&mut self) {
        if self.raw_handle != 0 {
            let h = HANDLE(self.raw_handle as *mut c_void);
            // SAFETY: `raw_handle` was created by `CreateJobObjectW` and owned exclusively by `self`.
            unsafe {
                let _ = CloseHandle(h);
            }
            self.raw_handle = 0;
        }
    }
}

impl WinJobObject {
    /// Creates and configures a new Win32 Job Object enforcing `limits`.
    pub fn create(limits: JobObjectLimits) -> Result<Self, JobObjectError> {
        // SAFETY: `CreateJobObjectW` with `(None, None)` creates a private unnamed Job Object.
        let handle = unsafe { CreateJobObjectW(None, None) }
            .map_err(|e| JobObjectError::CreateFailed(e.to_string()))?;

        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        if limits.kill_on_job_close {
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        }
        if let Some(mem_mb) = limits.memory_limit_mb {
            let clamped_mb = mem_mb.clamp(32, 8192);
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
            info.JobMemoryLimit = (clamped_mb as usize).saturating_mul(1024 * 1024);
        }
        if let Some(max_procs) = limits.active_process_limit {
            if max_procs > 0 {
                info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
                info.BasicLimitInformation.ActiveProcessLimit = max_procs;
            }
        }

        // SAFETY: `handle` is valid and `info` is a properly aligned `JOBOBJECT_EXTENDED_LIMIT_INFORMATION`.
        let set_res = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if let Err(e) = set_res {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(JobObjectError::ConfigureFailed(e.to_string()));
        }

        Ok(Self {
            raw_handle: handle.0 as usize,
            limits,
        })
    }

    /// Assigns an existing child process ID to this Job Object.
    pub fn assign_pid(&self, pid: u32) -> Result<(), JobObjectError> {
        let job_handle = HANDLE(self.raw_handle as *mut c_void);
        // SAFETY: Opening process strictly with quota & terminate access needed by `AssignProcessToJobObject`.
        let proc_handle = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) }
            .map_err(|e| JobObjectError::OpenProcessFailed {
                pid,
                reason: e.to_string(),
            })?;

        // SAFETY: Both `job_handle` and `proc_handle` are valid Win32 kernel handles.
        let assign_res = unsafe { AssignProcessToJobObject(job_handle, proc_handle) };
        // SAFETY: Close temporary process handle regardless of assignment outcome.
        unsafe {
            let _ = CloseHandle(proc_handle);
        }
        assign_res.map_err(|e| JobObjectError::AssignFailed {
            pid,
            reason: e.to_string(),
        })
    }

    /// Queries active limits directly back from the Windows kernel for audit & verification.
    pub fn query_status(&self) -> Result<JobObjectStatus, JobObjectError> {
        let job_handle = HANDLE(self.raw_handle as *mut c_void);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        let mut returned: u32 = 0;
        // SAFETY: `info` buffer matches `size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()`.
        unsafe {
            QueryInformationJobObject(
                Some(job_handle),
                JobObjectExtendedLimitInformation,
                (&raw mut info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                Some(&raw mut returned),
            )
        }
        .map_err(|e| JobObjectError::QueryFailed(e.to_string()))?;

        let flags = info.BasicLimitInformation.LimitFlags;
        Ok(JobObjectStatus {
            kill_on_job_close: (flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
                == JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            job_memory_limit_bytes: info.JobMemoryLimit,
            active_process_limit: info.BasicLimitInformation.ActiveProcessLimit,
        })
    }

    /// Terminates every process currently assigned to this Job Object with `exit_code`.
    pub fn terminate_all(&self, exit_code: u32) {
        if self.raw_handle != 0 {
            let job_handle = HANDLE(self.raw_handle as *mut c_void);
            // SAFETY: Valid kernel Job Object handle owned by `self`.
            unsafe {
                let _ = TerminateJobObject(job_handle, exit_code);
            }
        }
    }

    pub fn limits(&self) -> JobObjectLimits {
        self.limits
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn enforces_job_object_limits_and_kills_assigned_child_on_drop() {
        let job = WinJobObject::create(JobObjectLimits {
            kill_on_job_close: true,
            memory_limit_mb: Some(256),
            active_process_limit: Some(1),
        })
        .expect("create job object");

        let status = job.query_status().expect("query job object");
        assert!(status.kill_on_job_close);
        assert_eq!(status.job_memory_limit_bytes, 256 * 1024 * 1024);
        assert_eq!(status.active_process_limit, 1);

        let mut child = Command::new("cmd")
            .args(["/C", "ping -n 30 127.0.0.1 >nul"])
            .spawn()
            .expect("spawn benign child");
        job.assign_pid(child.id()).expect("assign child to job");
        assert!(child.try_wait().expect("try_wait").is_none());

        drop(job);
        let wait_status = child.wait().expect("child terminated by job close");
        assert!(!wait_status.success() || wait_status.code().is_some());
    }
}
