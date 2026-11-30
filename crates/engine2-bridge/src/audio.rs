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

/// Backends to try, in order, per host OS.
pub fn backend_candidates(os: OsKind) -> &'static [&'static str] {
    match os {
        OsKind::Linux => &["pa", "alsa", "none"],
        OsKind::Windows => &["dsound", "none"],
    }
}

/// Probe `qemu -audiodev help` and return the first usable backend.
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
    candidates
        .iter()
        .find(|c| text.lines().any(|l| l.trim() == **c))
        .map(|c| c.to_string())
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
