//! Engine02 hardware bridge.
//!
//! The bridge is the performance-critical layer between the Android guest and
//! the host hardware. It is split into focused bridges:
//!
//! - [`adb`]: pure-Rust ADB client (server protocol + sync protocol) used for
//!   app installation, boot detection, tuning, volume/vibration, screencaps.
//! - [`vnc`]: pure-Rust RFB (VNC) client that feeds the guest screen into the
//!   Engine02 UI and forwards host keyboard/mouse into the guest.
//! - [`gpu`]: host GPU vendor detection (Intel / AMD / NVIDIA) to select the
//!   right QEMU graphics backend.
//! - [`audio`]: host audio backend wiring (PulseAudio on Linux, DirectSound
//!   on Windows).
//! - [`net`]: user-mode NAT port forwarding for ADB and game matchmaking.
//! - [`perf`]: accelerator detection (KVM/WHPX/HAX/TCG) and the guest tuning
//!   commands applied for low-end machines.

pub mod adb;
pub mod audio;
pub mod gpu;
pub mod net;
pub mod perf;
pub mod vnc;

pub use adb::AdbClient;
pub use gpu::{detect_gpu_vendor, GpuVendor};
pub use vnc::{VncHandle, VncSession};
