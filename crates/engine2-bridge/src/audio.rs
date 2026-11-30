//! Audio bridge: host backend selection and guest volume helpers.
//!
//! QEMU builds vary wildly in which audio drivers they compile in (Debian
//! splits the GUI/audio stack out of `qemu-system-x86`; official Windows
//! builds include DirectSound). Hardcoding a backend name makes QEMU exit
//! at startup with "Unknown audio driver", killing the whole VM - so the
//! backend is PROBED from `qemu -audiodev help` and audio is skipped
//! entirely when no usable driver exists.

use engine2_core::qemu::OsKind;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Backends to try, in order, per host OS.
pub fn backend_candidates(os: OsKind) -> &'static [&'static str] {
    match os {
        OsKind::Linux => &["pa", "alsa", "none"],
        OsKind::Windows => &["dsound", "none"],
    }
}

/// Probe `qemu -audiodev help` and return the first backend that actually
/// initializes. Listing a driver is not enough: `-audiodev pa` on a machine
/// without a Pulse daemon makes QEMU EXIT at startup ("pa_context_connect
/// failed"), which killed every CI boot until we started test-driving it.
/// `None` = no usable audio driver; callers must omit `-audiodev`.
pub fn probe_backend(qemu: &Path) -> Option<String> {
    let out = Command::new(qemu)
        .arg("-audiodev")
        .arg("help")
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let candidates = backend_candidates(if cfg!(target_os = "windows") {
        OsKind::Windows
    } else {
        OsKind::Linux
    });
    for cand in candidates {
        // Skip drivers the build does not even know about.
        if !text.lines().any(|l| l.trim() == *cand) {
            continue;
        }
        if backend_boots(qemu, cand) {
            return Some(cand.to_string());
        }
    }
    None
}

/// Try to actually start QEMU with the candidate backend; a backend that
/// fails to initialize kills QEMU within the first moments.
fn backend_boots(qemu: &Path, backend: &str) -> bool {
    let mut child = match Command::new(qemu)
        .args([
            "-name",
            "engine2-audio-probe",
            "-machine",
            "pc,accel=tcg",
            "-audiodev",
            &format!("{backend},id=snd0"),
            "-device",
            "intel-hda",
            "-device",
            "hda-duplex,audiodev=snd0",
            "-display",
            "none",
            "-nic",
            "none",
            "-serial",
            "none",
            "-monitor",
            "none",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    // Give it 1.5 s: a broken backend exits immediately, a working one stays.
    std::thread::sleep(Duration::from_millis(1500));
    match child.try_wait() {
        // Still alive = backend initialized fine.
        Ok(None) => {
            let _ = child.kill();
            let _ = child.wait();
            true
        }
        // Exited (any code) = backend init failed.
        Ok(Some(_)) => false,
        Err(_) => false,
    }
}

/// `-audiodev` arguments for a probed backend (None = no audio at all).
pub fn audiodev_args(backend: Option<&str>) -> Vec<String> {
    match backend {
        None => Vec::new(),
        Some(b) => vec!["-audiodev".into(), format!("{b},id=snd0")],
    }
}

/// Guest-facing HDA device arguments (must follow the `-audiodev` above).
pub fn hda_args() -> Vec<String> {
    vec![
        "-device".into(),
        "intel-hda".into(),
        "-device".into(),
        "hda-duplex,audiodev=snd0".into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_never_panics_and_skips_unknown() {
        // A nonexistent binary -> None (no crash).
        assert!(probe_backend(Path::new("/nonexistent/qemu-bin")).is_none());
        // Candidate list always ends with "none" so a probe on a real QEMU
        // can never come back empty-handed.
        for os in [OsKind::Linux, OsKind::Windows] {
            assert_eq!(*backend_candidates(os).last().unwrap(), "none");
        }
    }

    #[test]
    fn audiodev_args_shape() {
        assert!(audiodev_args(None).is_empty());
        assert_eq!(
            audiodev_args(Some("alsa")),
            vec!["-audiodev", "alsa,id=snd0"]
        );
        assert_eq!(hda_args().len(), 4);
    }
}
