//! QEMU launch-plan builder and binary probes.
//!
//! Engine02 drives a system `qemu-system-x86_64` process as the VM runtime -
//! the same architectural decision made by Google's own Android Emulator
//! (a customized QEMU). All guest <-> host integration (ADB, VNC screen,
//! audio, networking) hangs off the arguments produced here.

use crate::config::{GpuMode, InstanceConfig};
use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsKind {
    Linux,
    Windows,
}

pub fn detect_os() -> OsKind {
    if cfg!(target_os = "windows") {
        OsKind::Windows
    } else {
        OsKind::Linux
    }
}

impl OsKind {
    pub fn qemu_exe(&self) -> &'static str {
        match self {
            OsKind::Linux => "qemu-system-x86_64",
            OsKind::Windows => "qemu-system-x86_64.exe",
        }
    }
}

/// Locate a usable `qemu-system-x86_64` binary.
pub fn find_qemu(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        if p.exists() {
            return Some(p.to_path_buf());
        }
        let with_exe = p.join(detect_os().qemu_exe());
        if with_exe.exists() {
            return Some(with_exe);
        }
    }
    // PATH search
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join(detect_os().qemu_exe());
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    // Well-known install locations
    let candidates: Vec<PathBuf> = match detect_os() {
        OsKind::Linux => vec![
            PathBuf::from("/usr/bin/qemu-system-x86_64"),
            PathBuf::from("/usr/local/bin/qemu-system-x86_64"),
            PathBuf::from("/snap/bin/qemu-system-x86_64"),
        ],
        OsKind::Windows => vec![
            PathBuf::from(r"C:\Program Files\qemu\qemu-system-x86_64.exe"),
            PathBuf::from(r"C:\Program Files\QEMU\qemu-system-x86_64.exe"),
            PathBuf::from(r"C:\Program Files (x86)\qemu\qemu-system-x86_64.exe"),
        ],
    };
    candidates.into_iter().find(|c| c.exists())
}

/// Run `<qemu> -accel help` and return the accelerator names it supports.
pub fn list_accelerators(qemu: &Path) -> Result<Vec<String>> {
    let out = Command::new(qemu)
        .arg("-accel")
        .arg("help")
        .output()
        .with_context(|| format!("failed to execute {}", qemu.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut accels = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("Accelerators supported") {
            continue;
        }
        // Lines look like: "  kvm" / "  tcg"
        let name = line.split_whitespace().next().unwrap_or("");
        if !name.is_empty() && !name.contains(':') {
            accels.push(name.to_string());
        }
    }
    Ok(accels)
}

/// Run `<qemu> -device help` and return the device names it supports.
pub fn list_qemu_devices(qemu: &Path) -> Result<Vec<String>> {
    let out = Command::new(qemu)
        .arg("-device")
        .arg("help")
        .output()
        .with_context(|| format!("failed to execute {}", qemu.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut devices = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.trim().split_whitespace().next() {
            if name.contains("virtio-gpu")
                || name.contains("intel-hda")
                || name.contains("usb-tablet")
            {
                devices.push(name.trim_end_matches(',').to_string());
            }
        }
    }
    Ok(devices)
}

pub fn supports_device(qemu: &Path, name_contains: &str) -> bool {
    list_qemu_devices(qemu)
        .map(|d| d.iter().any(|n| n.contains(name_contains)))
        .unwrap_or(false)
}

/// Is /dev/kvm actually usable? Some CI runners expose /dev/kvm as a device
/// node the user cannot open ("Permission denied"), which makes QEMU exit at
/// startup. `qemu -accel help` still LISTS kvm there, so we must test-open it.
pub fn kvm_usable() -> bool {
    if cfg!(target_os = "windows") {
        return false; // WHPX is chosen on Windows instead; no /dev/kvm there.
    }
    match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
    {
        Ok(_) => true,
        Err(_) => false,
    }
}

/// Choose an accelerator: KVM on Linux, WHPX on Windows, TCG as last resort.
pub fn pick_accel(available: &[String], os: OsKind) -> &'static str {
    let has = |n: &str| available.iter().any(|a| a == n);
    match os {
        OsKind::Linux => {
            if has("kvm") && kvm_usable() {
                "kvm"
            } else if has("xen") {
                "xen"
            } else {
                "tcg"
            }
        }
        OsKind::Windows => {
            if has("whpx") {
                "whpx"
            } else if has("hax") {
                "hax"
            } else {
                "tcg"
            }
        }
    }
}

/// A fully resolved VM launch: program + argv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPlan {
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl LaunchPlan {
    /// Convenience for logging/testing.
    pub fn cmdline(&self) -> String {
        let mut s = self.program.display().to_string();
        for a in &self.args {
            s.push(' ');
            s.push_str(a);
        }
        s
    }
}

/// Build the QEMU command line for the instance.
///
/// `accel` is one of "kvm" | "whpx" | "hax" | "tcg" (see [`pick_accel`]).
/// `virgl_ok` should come from [`supports_device`] for "virtio-gpu-gl".
pub fn build_launch(
    cfg: &InstanceConfig,
    qemu: &Path,
    disk: &Path,
    iso: Option<&Path>,
    accel: &str,
    virgl_ok: bool,
    os: OsKind,
    disk_fmt: &str,
    qemu_data_dirs: &[PathBuf],
    audio_backend: Option<&str>,
) -> Result<LaunchPlan> {
    if cfg.ram_mb < 512 {
        return Err(anyhow!(
            "refusing to launch with less than 512 MB guest RAM"
        ));
    }
    if cfg.cpu_cores == 0 {
        return Err(anyhow!("refusing to launch with zero CPU cores"));
    }

    let mut args: Vec<String> = Vec::new();

    args.push("-name".into());
    args.push(format!("Engine02-{}", cfg.name));

    // Machine + accelerator. "pc" machine keeps maximum compatibility with
    // Android-x86 / Bliss OS installer images.
    args.push("-machine".into());
    args.push(format!("pc,accel={accel}"));

    // CPU model: host passthrough under KVM. TCG needs `-cpu max` because the
    // default qemu64 CPU lacks SSE4.2/POPCNT-class features that ART's
    // preloaded framework code paths rely on, which used to end in zygote
    // JNI aborts mid-boot. WHPX keeps its safe defaults.
    if accel == "kvm" {
        args.push("-cpu".into());
        args.push("host".into());
    } else if accel == "tcg" {
        args.push("-cpu".into());
        args.push("max".into());
    }

    args.push("-smp".into());
    args.push(format!("{}", cfg.cpu_cores));
    args.push("-m".into());
    args.push(format!("{}M", cfg.ram_mb));

    // Guest disk. Format is "raw" for instances created by the guided
    // installer and "qcow2" for all-in-one bundle overlays (backed by the
    // bundled read-only system image).
    args.push("-drive".into());
    args.push(format!(
        "file={},if=virtio,format={disk_fmt}",
        disk.display()
    ));

    // When running from the all-in-one bundle, point QEMU at its own BIOS /
    // keymap directories so the binary is fully self-contained.
    for d in qemu_data_dirs {
        args.push("-L".into());
        args.push(d.display().to_string());
    }

    // Guided first-install boot from ISO.
    if let Some(iso) = iso {
        args.push("-drive".into());
        args.push(format!("file={},media=cdrom,readonly=on", iso.display()));
        args.push("-boot".into());
        args.push("d".into());
    }

    // Graphics backend. IMPORTANT: in the non-virgl paths we do NOT pass
    // -device virtio-gpu-pci; QEMU's default VGA stays in place so that
    // SeaBIOS/GRUB/kernel fbcon render to the display the VNC server mirrors.
    // A bare virtio-gpu device has no console output on Android-x86 8.1/9
    // (no fbcon backend), which leaves the guest screen permanently black.
    //
    // The DEFAULT VGA (QEMU "std", i.e. the bochs device) must be avoided:
    // the Android-x86 8.1 kernel binds its bochs-drm KMS driver to it, and
    // that driver dies in a TTM use-after-free (ttm_bo_vm_open -> kernel
    // panic -> reboot loop) as soon as SurfaceFlinger opens the DRM device.
    // cirrus-vga has no DRM/KMS driver in this kernel at all - the built-in
    // vesafb provides /dev/graphics/fb0 instead - so it is both stable and
    // visible. Users can still override via extra_qemu_args ("-vga ...").
    let want_virgl =
        matches!(cfg.gpu_mode, GpuMode::Auto | GpuMode::Virgl) && os == OsKind::Linux && virgl_ok;
    let user_sets_vga = cfg
        .extra_qemu_args
        .iter()
        .any(|a| a.trim().eq("-vga") || a.trim().starts_with("-vga"));
    match cfg.gpu_mode {
        GpuMode::Software => {
            args.extend(["-display".into(), "none".into()]);
        }
        _ if want_virgl => {
            // egl-headless provides the host EGL context virgl needs while we
            // render the guest screen over VNC.
            args.extend(["-display".into(), "egl-headless".into()]);
            args.extend(["-device".into(), "virtio-gpu-gl-pci".into()]);
        }
        _ => {
            args.extend(["-display".into(), "none".into()]);
        }
    }
    if !want_virgl && !user_sets_vga {
        args.push("-vga".into());
        args.push("cirrus".into());
    }

    // Embedded guest screen over VNC (Engine02 renders it inside the UI).
    args.push("-vnc".into());
    args.push(format!("127.0.0.1:{}", cfg.vnc_display));

    // Networking: user-mode NAT + ADB port forward.
    let mut netdev = String::from("user,id=n0");
    netdev.push_str(&format!(",hostfwd=tcp:127.0.0.1:{}-:5555", cfg.adb_port));
    for (host, proto, guest) in &cfg.port_forwards {
        netdev.push_str(&format!(
            ",hostfwd={}:127.0.0.1:{}-:{}",
            proto.as_str(),
            host,
            guest
        ));
    }
    args.push("-netdev".into());
    args.push(netdev);
    args.push("-device".into());
    args.push("virtio-net-pci,netdev=n0".into());

    // Input devices: USB tablet = absolute pointer (clean touch mapping via VNC).
    args.push("-usb".into());
    args.push("-device".into());
    args.push("usb-kbd".into());
    args.push("-device".into());
    args.push("usb-tablet".into());

    // Audio: only when the probed host backend exists (see bridge::audio).
    // Hardcoding "pa" made QEMU exit at startup on builds without it.
    if let Some(backend) = audio_backend {
        args.push("-audiodev".into());
        args.push(format!("{backend},id=snd0"));
        args.push("-device".into());
        args.push("intel-hda".into());
        args.push("-device".into());
        args.push("hda-duplex,audiodev=snd0".into());
    }

    // Keep stdio clean; Engine02 talks to the guest over ADB/VNC only.
    args.push("-serial".into());
    args.push("none".into());
    args.push("-monitor".into());
    args.push("none".into());

    for extra in &cfg.extra_qemu_args {
        if !extra.trim().is_empty() {
            args.push(extra.trim().to_string());
        }
    }

    Ok(LaunchPlan {
        program: qemu.to_path_buf(),
        args,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::InstanceConfig;

    fn plan(accel: &str, virgl: bool) -> LaunchPlan {
        let cfg = InstanceConfig::new_default("t");
        build_launch(
            &cfg,
            Path::new("/usr/bin/qemu-system-x86_64"),
            Path::new("/tmp/t/disk.img"),
            None,
            accel,
            virgl,
            OsKind::Linux,
            "raw",
            &[],
            Some("pa"),
        )
        .unwrap()
    }

    #[test]
    fn required_flags_present() {
        let p = plan("kvm", true);
        let j = p.args.join(" ");
        assert!(j.contains("-machine pc,accel=kvm"));
        assert!(j.contains("-m 3072M"));
        assert!(j.contains("-smp 4"));
        assert!(j.contains("hostfwd=tcp:127.0.0.1:5555-:5555"));
        assert!(j.contains("-vnc 127.0.0.1:1"));
        assert!(j.contains("usb-tablet"));
        assert!(j.contains("virtio-gpu-gl-pci"));
        assert!(j.contains("-display egl-headless"));
        assert_eq!(p.program, PathBuf::from("/usr/bin/qemu-system-x86_64"));
    }

    #[test]
    fn tcg_falls_back_to_cirrus_vga() {
        let p = plan("tcg", false);
        let j = p.args.join(" ");
        assert!(j.contains("accel=tcg"));
        assert!(!j.contains("egl-headless"));
        // No virtio-gpu device; the bochs/std VGA panics this kernel's
        // bochs-drm KMS driver (TTM use-after-free), so TCG boots with
        // cirrus (vesafb gives the guest a visible framebuffer instead).
        assert!(!j.contains("virtio-gpu"));
        assert!(j.contains("-vga cirrus"));
        assert!(j.contains("-cpu max"));
    }

    #[test]
    fn user_vga_override_wins() {
        let mut cfg = InstanceConfig::new_default("t");
        cfg.extra_qemu_args = vec!["-vga".into(), "std".into()];
        let p = build_launch(
            &cfg,
            Path::new("/usr/bin/qemu-system-x86_64"),
            Path::new("/tmp/t/disk.img"),
            None,
            "tcg",
            false,
            OsKind::Linux,
            "qcow2",
            &[],
            None,
        )
        .expect("launch plan");
        let j = p.args.join(" ");
        assert!(j.contains("-vga std"));
        assert!(!j.contains("-vga cirrus"));
    }

    #[test]
    fn iso_boot_flags() {
        let cfg = InstanceConfig::new_default("t");
        let p = build_launch(
            &cfg,
            Path::new("/usr/bin/qemu-system-x86_64"),
            Path::new("/tmp/t/disk.img"),
            Some(Path::new("/tmp/t/install.iso")),
            "kvm",
            false,
            OsKind::Linux,
            "raw",
            &[],
            Some("pa"),
        )
        .unwrap();
        let j = p.args.join(" ");
        assert!(j.contains("media=cdrom"));
        assert!(j.contains("-boot d"));
    }

    #[test]
    fn audio_off_omits_backend() {
        let mut cfg = InstanceConfig::new_default("t");
        cfg.audio_enabled = false;
        let p = build_launch(
            &cfg,
            Path::new("/usr/bin/qemu-system-x86_64"),
            Path::new("/tmp/t/disk.img"),
            None,
            "kvm",
            false,
            OsKind::Windows,
            "raw",
            &[],
            None,
        )
        .unwrap();
        let j = p.args.join(" ");
        assert!(!j.contains("audiodev"));
    }

    #[test]
    fn unknown_audio_backend_omits_audio() {
        // A QEMU without the "pa" driver must launch WITHOUT audio instead
        // of dying at startup (regression test).
        let cfg = InstanceConfig::new_default("t");
        let p = build_launch(
            &cfg,
            Path::new("/usr/bin/qemu-system-x86_64"),
            Path::new("/tmp/t/disk.img"),
            None,
            "kvm",
            false,
            OsKind::Linux,
            "raw",
            &[],
            None,
        )
        .unwrap();
        let j = p.args.join(" ");
        assert!(!j.contains("audiodev"));
        assert!(j.contains("-vnc"));
    }

    #[test]
    fn qcow2_disk_and_bundle_data_dirs() {
        let cfg = InstanceConfig::new_default("t");
        let dirs = vec![PathBuf::from("/opt/Engine02/runtime/qemu/usr/share/qemu")];
        let p = build_launch(
            &cfg,
            Path::new("/opt/Engine02/runtime/qemu/usr/bin/qemu-system-x86_64"),
            Path::new("/tmp/t/overlay.qcow2"),
            None,
            "kvm",
            false,
            OsKind::Linux,
            "qcow2",
            &dirs,
            Some("pa"),
        )
        .unwrap();
        let j = p.args.join(" ");
        assert!(j.contains("format=qcow2"));
        assert!(j.contains("-L /opt/Engine02/runtime/qemu/usr/share/qemu"));
    }

    #[test]
    fn port_forward_args() {
        use crate::config::Protocol;
        let mut cfg = InstanceConfig::new_default("t");
        cfg.port_forwards.push((27015, Protocol::Udp, 27015));
        let p = build_launch(
            &cfg,
            Path::new("/usr/bin/qemu-system-x86_64"),
            Path::new("/tmp/t/disk.img"),
            None,
            "kvm",
            false,
            OsKind::Linux,
            "raw",
            &[],
            Some("pa"),
        )
        .unwrap();
        let j = p.args.join(" ");
        assert!(j.contains("hostfwd=udp:127.0.0.1:27015-:27015"));
    }
}
