//! Hardware GPU telemetry via NVIDIA NVML and 95% VRAM budget enforcement.
//!
//! Role in SON architecture:
//! - Supplies real-time RTX 4060 (8 GB) VRAM usage, GPU utilization, and temperature
//!   to `SonOrchestrator` (`son-core`), `AdaptiveResourceGovernor` (`son-runtime`),
//!   and `ModelResourceManager` (`resource_manager.rs`).
//! - Tracks logical per-slot VRAM reservations (`reserve` / `release`) to block
//!   allocations that would push projected usage past `MAX_VRAM_PERCENT` (95%).
//!
//! Crucial invariants:
//! - NVML initialization happens once lazily (`SHARED_NVML`); if NVML drivers are
//!   unavailable, `snapshot` degrades gracefully to an 8188 MB fallback budget backed
//!   by tracked reservations without crashing.

use nvml_wrapper::Nvml;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;
use thiserror::Error;

static SHARED_NVML: LazyLock<Mutex<Option<Nvml>>> = LazyLock::new(|| Mutex::new(Nvml::init().ok()));

/// Hard upper ceiling on VRAM occupancy percentage (safety guardrail).
pub const MAX_VRAM_PERCENT: f64 = 95.0;
/// Hard upper ceiling on GPU compute utilization percentage (safety guardrail).
pub const MAX_COMPUTE_PERCENT: f64 = 95.0;

/// GPU telemetry and VRAM reservation errors.
#[derive(Debug, Error)]
pub enum GpuError {
    #[error("NVML unavailable: {0}")]
    NvmlUnavailable(String),

    #[error("VRAM budget ceiling exceeded ({projected_mb} MB > {limit_mb} MB 95% ceiling)")]
    VramCeilingExceeded { projected_mb: u64, limit_mb: u64 },
}

/// Point-in-time hardware GPU metrics combined with logical slot reservations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuMetricsSnapshot {
    pub nvml_available: bool,
    pub device_name: String,
    pub vram_used_mb: u64,
    pub vram_total_mb: u64,
    pub vram_used_percent: f64,
    pub gpu_util_percent: u32,
    pub temperature_c: u32,
    pub reserved_mb: u64,
    pub within_95pct_ceiling: bool,
}

/// Hardware-aware RTX 4060 (8 GB VRAM) NVML telemetry & 95% budget guard.
pub struct GpuManager {
    reservations: Mutex<HashMap<String, u64>>,
    fallback_total_mb: u64,
}

impl std::fmt::Debug for GpuManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuManager")
            .field("nvml_available", &SHARED_NVML.lock().is_some())
            .finish()
    }
}

impl Default for GpuManager {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuManager {
    pub fn new() -> Self {
        let _ = &*SHARED_NVML;
        Self {
            reservations: Mutex::new(HashMap::new()),
            fallback_total_mb: 8188,
        }
    }

    /// Query live NVML device 0 metrics, falling back to tracked reservations if NVML is absent.
    pub fn snapshot(&self) -> GpuMetricsSnapshot {
        let reserved_mb: u64 = self.reservations.lock().values().copied().sum();
        let guard = SHARED_NVML.lock();
        if let Some(ref nvml) = *guard {
            if let Ok(dev) = nvml.device_by_index(0) {
                let name = dev
                    .name()
                    .unwrap_or_else(|_| "NVIDIA RTX 4060 Laptop GPU".to_string());
                let mem = dev.memory_info();
                let util = dev.utilization_rates();
                let temp = dev
                    .temperature(nvml_wrapper::enum_wrappers::device::TemperatureSensor::Gpu)
                    .unwrap_or(0);

                if let Ok(m) = mem {
                    let total_mb = (m.total / (1024 * 1024)).max(1);
                    let used_mb = m.used / (1024 * 1024);
                    let used_pct = (used_mb as f64 / total_mb as f64) * 100.0;
                    let util_pct = util.map(|u| u.gpu).unwrap_or(0);
                    let within =
                        used_pct <= MAX_VRAM_PERCENT && (util_pct as f64) <= MAX_COMPUTE_PERCENT;
                    return GpuMetricsSnapshot {
                        nvml_available: true,
                        device_name: name,
                        vram_used_mb: used_mb,
                        vram_total_mb: total_mb,
                        vram_used_percent: (used_pct * 10.0).round() / 10.0,
                        gpu_util_percent: util_pct,
                        temperature_c: temp,
                        reserved_mb,
                        within_95pct_ceiling: within,
                    };
                }
            }
        }

        // Fallback path for headless/non-NVIDIA environments using logical reservation accounting.
        let used_pct = (reserved_mb as f64 / self.fallback_total_mb as f64) * 100.0;
        GpuMetricsSnapshot {
            nvml_available: false,
            device_name: "RTX 4060 (NVML fallback)".to_string(),
            vram_used_mb: reserved_mb,
            vram_total_mb: self.fallback_total_mb,
            vram_used_percent: (used_pct * 10.0).round() / 10.0,
            gpu_util_percent: 0,
            temperature_c: 0,
            reserved_mb,
            within_95pct_ceiling: used_pct <= MAX_VRAM_PERCENT,
        }
    }

    /// Reserve `vram_mb` for `slot` unless total reservations would exceed 95% of `vram_total_mb`.
    pub fn reserve(&self, slot: &str, vram_mb: u64) -> Result<(), GpuError> {
        let snap = self.snapshot();
        let limit_mb = ((snap.vram_total_mb as f64) * (MAX_VRAM_PERCENT / 100.0)) as u64;
        let mut guard = self.reservations.lock();
        // Exclude `slot` itself so re-reserving or resizing an existing slot is idempotent.
        let current_other: u64 = guard
            .iter()
            .filter(|(k, _)| k.as_str() != slot)
            .map(|(_, v)| *v)
            .sum();
        let projected = current_other + vram_mb;
        if projected > limit_mb {
            return Err(GpuError::VramCeilingExceeded {
                projected_mb: projected,
                limit_mb,
            });
        }
        guard.insert(slot.to_string(), vram_mb);
        Ok(())
    }

    pub fn release(&self, slot: &str) {
        self.reservations.lock().remove(slot);
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn enforces_95_percent_vram_ceiling_and_reads_hardware_telemetry() {
        let gpu = GpuManager::new();
        let snap = gpu.snapshot();
        assert!(snap.vram_total_mb >= 4096);
        assert!(gpu.reserve("llm", 4500).is_ok());
        assert!(gpu.reserve("giant_model", 16_000).is_err());
        gpu.release("llm");
    }
}
