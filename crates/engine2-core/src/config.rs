use serde::{Deserialize, Serialize};

/// Graphics pipeline selected for the guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GpuMode {
    /// Pick the best backend the host supports (virgl > plain virtio).
    #[default]
    Auto,
    /// virtio-gpu with virgl host GL acceleration (Linux host, QEMU with GL support).
    Virgl,
    /// Plain virtio-gpu 2D device; guest renders with its own stack (llvmpipe/SwiftShader).
    Virtio2D,
    /// Force software rendering end to end (last resort on very old GPUs).
    Software,
}

/// Transport protocol for a forwarded port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Protocol {
    #[default]
    Tcp,
    Udp,
}

impl Protocol {
    pub fn as_str(&self) -> &'static str {
        match self {
            Protocol::Tcp => "tcp",
            Protocol::Udp => "udp",
        }
    }
}

/// One emulator instance (VM) configuration.
///
/// Defaults target the Engine02 goal: playable Free Fire / PUBG-class games on
/// a 2-3 GB RAM, low-end CPU host, therefore 2 GB guest RAM and up to 4 cores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceConfig {
    pub name: String,
    /// Host port that is forwarded to guest adbd (5555). ADB serial is 127.0.0.1:<adb_port>.
    pub adb_port: u16,
    /// VNC display index; the guest screen is served on 127.0.0.1:<5900+vnc_display>.
    pub vnc_display: u16,
    pub ram_mb: u32,
    pub cpu_cores: u32,
    pub width: u32,
    pub height: u32,
    pub gpu_mode: GpuMode,
    pub audio_enabled: bool,
    /// Master volume 0..=100, applied through the ADB bridge once the guest is up.
    pub audio_volume: u8,
    /// Size of the sparse guest data disk in GiB.
    pub disk_gib: u32,
    /// Extra raw QEMU arguments appended verbatim (escape hatch for power users).
    pub extra_qemu_args: Vec<String>,
    /// (host_port, protocol, guest_port) forwarded into the guest (game matchmaking etc.).
    pub port_forwards: Vec<(u16, Protocol, u16)>,
    /// True once the guided Android installer has finished for this instance;
    /// subsequent boots skip the ISO/CD-ROM and boot straight from disk.
    pub installed: bool,
    /// Path (or file name) of the installer ISO chosen for the guided install.
    pub installer_iso: Option<String>,
    /// True when this instance boots a qcow2 overlay backed by the bundled
    /// read-only preinstalled system image (all-in-one bundle mode).
    #[serde(default)]
    pub overlay_backed: bool,
}

impl InstanceConfig {
    pub fn new_default(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            adb_port: 5555,
            vnc_display: 1,
            // 3 GB: Android 8.1 with GMS + dual zygote + webview_zygote does
            // not survive first boot (watchdog kills system_server in a
            // lowmem loop) inside 2 GB. Users can still dial it down in the
            // Settings tab for very small hosts.
            ram_mb: 3072,
            cpu_cores: 4,
            width: 1280,
            height: 720,
            gpu_mode: GpuMode::Auto,
            audio_enabled: true,
            audio_volume: 70,
            disk_gib: 8,
            extra_qemu_args: Vec::new(),
            port_forwards: Vec::new(),
            installed: false,
            installer_iso: None,
            overlay_backed: false,
        }
    }

    /// ADB serial this instance will present as from the host side.
    pub fn adb_serial(&self) -> String {
        format!("127.0.0.1:{}", self.adb_port)
    }

    /// Host TCP port of the VNC server backing the embedded guest screen.
    pub fn vnc_port(&self) -> u16 {
        5900 + self.vnc_display
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_target_low_end() {
        let c = InstanceConfig::new_default("t");
        assert!(c.ram_mb <= 3072, "guest RAM must stay in the 2-3 GB target");
        assert!(c.cpu_cores <= 4);
        assert_eq!(c.adb_serial(), "127.0.0.1:5555");
        assert_eq!(c.vnc_port(), 5901);
    }

    #[test]
    fn serde_roundtrip() {
        let c = InstanceConfig::new_default("round");
        let json = serde_json::to_string(&c).unwrap();
        let back: InstanceConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(c, back);
    }
}
