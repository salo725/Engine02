//! Audio bridge: host backend selection and guest volume helpers.
//!
//! QEMU receives an `-audiodev` backend per host OS (PulseAudio on Linux,
//! DirectSound on Windows) and an Intel HDA duplex card is exposed to the
//! guest. Guest-side volume is driven through the ADB bridge.

use engine2_core::qemu::OsKind;

/// `-audiodev` arguments for the host backend (empty when audio disabled).
pub fn audiodev_args(enabled: bool, os: OsKind) -> Vec<String> {
    if !enabled {
        return Vec::new();
    }
    let backend = match os {
        OsKind::Linux => "pa",
        OsKind::Windows => "dsound",
    };
    vec!["-audiodev".into(), format!("{backend},id=snd0")]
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
    use engine2_core::qemu::OsKind;

    #[test]
    fn backend_per_os() {
        assert_eq!(
            audiodev_args(true, OsKind::Linux),
            vec!["-audiodev", "pa,id=snd0"]
        );
        assert_eq!(
            audiodev_args(true, OsKind::Windows),
            vec!["-audiodev", "dsound,id=snd0"]
        );
        assert!(audiodev_args(false, OsKind::Linux).is_empty());
        assert_eq!(hda_args().len(), 4);
    }
}
