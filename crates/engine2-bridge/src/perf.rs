//! Performance bridge: hardware acceleration detection and the low-end
//! machine tuning profile.
//!
//! On a 2-3 GB RAM host the difference between a playable and a slideshow
//! experience is made by: hardware virtualization (KVM/WHPX vs TCG), the
//! sparse raw disk, disabled animations, trimmed bloat packages and a sane
//! RAM/CPU budget. This module centralizes all of it.

use anyhow::Result;
use engine2_core::config::InstanceConfig;
use engine2_core::hw;
use engine2_core::qemu::{detect_os, list_accelerators, pick_accel, OsKind};
use std::path::Path;

/// Detected acceleration setup.
#[derive(Debug, Clone)]
pub struct AccelInfo {
    pub available: Vec<String>,
    pub chosen: String,
    pub accelerated: bool,
}

impl AccelInfo {
    pub fn detect(qemu: &Path) -> Result<Self> {
        let available = list_accelerators(qemu)?;
        let chosen = pick_accel(&available, detect_os()).to_string();
        let accelerated = chosen != "tcg";
        Ok(Self {
            available,
            chosen,
            accelerated,
        })
    }
}

/// Guest shell commands that shave latency on low-end machines.
pub const PERFORMANCE_TUNES: &[&str] = &[
    "settings put global window_animation_scale 0.0",
    "settings put global transition_animation_scale 0.0",
    "settings put global animator_duration_scale 0.0",
    "settings put global window_animation_duration 0",
    "settings put global always_on_display 0",
    "settings put global ambient_enabled 0",
];

/// Apply the tuning profile through the ADB bridge.
pub fn apply_tunes(adb: &crate::adb::AdbClient) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for cmd in PERFORMANCE_TUNES {
        let r = adb.shell(cmd).unwrap_or_else(|e| format!("error: {e}"));
        out.push(format!("{cmd} -> {}", r.trim()));
    }
    Ok(out)
}

/// Sanity-check the instance budget against the host and return warnings.
pub fn resource_warnings(cfg: &InstanceConfig) -> Vec<String> {
    let mut w = Vec::new();
    let cores = hw::cpu_count();
    if cfg.cpu_cores > cores {
        w.push(format!(
            "instance requests {} cores but host has {} logical CPUs",
            cfg.cpu_cores, cores
        ));
    }
    if let Some(ram) = hw::total_ram_bytes() {
        let need = cfg.ram_mb as u64 * 1024 * 1024;
        // Guest + QEMU overhead + host desktop: require ~1.5x headroom.
        if need * 3 / 2 > ram {
            w.push(format!(
                "host RAM ({:.1} GB) is tight for a {} MB guest on a low-end machine",
                ram as f64 / 1073741824.0,
                cfg.ram_mb
            ));
        }
    }
    if !cfg.audio_enabled {
        w.push("audio disabled (saves a little CPU on very low-end hosts)".into());
    }
    w
}

/// Human-friendly acceleration hint for the UI/doctor output.
pub fn accel_hint(info: &AccelInfo, os: OsKind) -> String {
    match os {
        OsKind::Linux => {
            if info.accelerated {
                format!("KVM active ({})", info.chosen)
            } else {
                "TCG software emulation (install qemu-kvm and ensure /dev/kvm is accessible)".into()
            }
        }
        OsKind::Windows => {
            if info.accelerated {
                format!("WHPX/HAX active ({})", info.chosen)
            } else {
                "TCG software emulation (enable Windows Hypervisor Platform in Optional Features)"
                    .into()
            }
        }
    }
}

/// Quick check used by `doctor`: is /dev/kvm usable (Linux only)?
pub fn kvm_dev_available() -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    std::fs::metadata("/dev/kvm").is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine2_core::config::InstanceConfig;

    #[test]
    fn tunes_non_empty_and_safe() {
        assert!(PERFORMANCE_TUNES.len() >= 4);
        assert!(PERFORMANCE_TUNES
            .iter()
            .all(|t| t.starts_with("settings put ")));
    }

    #[test]
    fn warnings_respect_host() {
        let mut cfg = InstanceConfig::new_default("t");
        cfg.cpu_cores = hw::cpu_count() + 32;
        cfg.ram_mb = 1024 * 1024; // absurd
        let w = resource_warnings(&cfg);
        assert!(w.iter().any(|x| x.contains("cores")));
    }

    #[test]
    fn kvm_dev_compiles() {
        let _ = kvm_dev_available();
    }
}
