//! Engine02 core crate.
//!
//! Holds the instance configuration model, the QEMU launch-plan builder
//! (the single source of truth for how a guest VM is started) and the VM
//! lifecycle helpers (start / stop / status via pid files).
//!
//! The crate is intentionally dependency-light so it can be reused by the
//! GUI, the CLI and unit tests alike.

pub mod bundle;
pub mod config;
pub mod hw;
pub mod instance;
pub mod paths;
pub mod qemu;

pub use bundle::Bundle;

pub use config::{GpuMode, InstanceConfig, Protocol};
pub use instance::{InstanceDirs, RunningVm};
pub use qemu::{
    build_launch, detect_os, find_qemu, list_qemu_devices, supports_device, LaunchPlan, OsKind,
};
