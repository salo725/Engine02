//! Engine02 image manager.
//!
//! Engine02 does NOT build AOSP (that would need days of compilation on a
//! low-end machine). Instead it downloads prebuilt Android-x86 / Bliss OS
//! images, verifies them, and applies a lightweight "game trim" through the
//! ADB bridge after first boot - the pragmatic path used by every commercial
//! lightweight emulator.
//!
//! Also downloads Google's official Android platform-tools (adb) zip.

use anyhow::{anyhow, bail, Context, Result};
use engine2_bridge::adb::AdbClient;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

/// A downloadable system image source.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageSource {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    /// Android version it ships.
    pub android: &'static str,
    /// True when small enough / tuned enough for 2-3 GB hosts.
    pub low_end_friendly: bool,
}

/// Built-in sources. SHA-256 sums are intentionally not hardcoded here
/// (mirrors rotate); users can paste an expected sum and verification runs
/// automatically when provided.
pub fn builtin_sources() -> Vec<ImageSource> {
    vec![
        ImageSource {
            id: "android-x86-9",
            name: "Android-x86 9.0-r2 (64-bit)",
            url: "https://osdn.net/dl/android-x86/android-x86_64-9.0-r2.iso",
            android: "9",
            low_end_friendly: true,
        },
        ImageSource {
            id: "android-x86-81",
            name: "Android-x86 8.1-r6 (64-bit, lighter)",
            url: "https://osdn.net/dl/android-x86/android-x86_64-8.1-r6.iso",
            android: "8.1",
            low_end_friendly: true,
        },
    ]
}

/// Google's official platform-tools zip per host OS.
pub fn platform_tools_url() -> &'static str {
    if cfg!(target_os = "windows") {
        "https://dl.google.com/android/repository/platform-tools-latest-windows.zip"
    } else {
        "https://dl.google.com/android/repository/platform-tools-latest-linux.zip"
    }
}

/// Streaming downloader with progress callback and optional SHA-256 check.
pub struct Downloader {
    agent: ureq::Agent,
}

impl Downloader {
    pub fn new() -> Self {
        Self {
            agent: ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(20))
                .build(),
        }
    }

    /// Download `url` to `dest`, reporting (bytes_done, bytes_total).
    /// When `expected_sha256` is Some and mismatched, the file is deleted
    /// and an error returned.
    pub fn download(
        &self,
        url: &str,
        dest: &Path,
        expected_sha256: Option<&str>,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<String> {
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p)?;
        }
        let resp = self
            .agent
            .get(url)
            .call()
            .map_err(|e| anyhow!("download failed: {e}"))?;
        let total = resp
            .header("Content-Length")
            .and_then(|h| h.parse::<u64>().ok())
            .unwrap_or(0);

        let mut file =
            std::fs::File::create(dest).with_context(|| format!("creating {}", dest.display()))?;
        let mut reader = resp.into_reader();
        let mut hasher = Sha256::new();
        let mut done: u64 = 0;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            hasher.update(&buf[..n]);
            done += n as u64;
            progress(done, total);
        }
        file.flush()?;
        drop(file);

        let hex: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if let Some(expected) = expected_sha256 {
            let expected = expected.trim().to_ascii_lowercase();
            if !expected.is_empty() && expected != hex {
                let _ = std::fs::remove_file(dest);
                bail!("SHA-256 mismatch: expected {expected}, got {hex} (file removed)");
            }
        }
        Ok(hex)
    }
}

impl Default for Downloader {
    fn default() -> Self {
        Self::new()
    }
}

/// Verify a file against a known SHA-256 (returns the actual hash).
pub fn verify_sha256(path: &Path, expected: &str) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let expected = expected.trim().to_ascii_lowercase();
    if !expected.is_empty() && expected != hex {
        bail!("SHA-256 mismatch: expected {expected}, got {hex}");
    }
    Ok(hex)
}

/// Extract a zip archive (platform-tools, Bliss zips) with path-safety checks.
pub fn extract_zip(src: &Path, dest_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dest_dir)?;
    let file = std::fs::File::open(src)?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(rel) = entry.enclosed_name() else {
            continue; // skip unsafe paths
        };
        let out_path = dest_dir.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(p) = out_path.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut out = std::fs::File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Some(mode) = entry.unix_mode() {
                    let _ =
                        std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(mode));
                }
            }
        }
    }
    Ok(())
}

/// Create a sparse raw guest disk via `qemu-img create -f raw`.
pub fn create_disk(qemu_img: &Path, path: &Path, gib: u32) -> Result<()> {
    if path.exists() {
        return Ok(()); // keep existing data
    }
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let out = std::process::Command::new(qemu_img)
        .args(["create", "-f", "raw"])
        .arg(path)
        .arg(format!("{gib}G"))
        .output()
        .with_context(|| format!("running {}", qemu_img.display()))?;
    if !out.status.success() {
        bail!(
            "qemu-img failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Build the qemu-img argument list for a copy-on-write overlay backed by
/// `backing` (the bundled, read-only preinstalled system image).
pub fn overlay_args(backing: &Path, overlay: &Path, gib: u32) -> Vec<String> {
    vec![
        "create".into(),
        "-f".into(),
        "qcow2".into(),
        "-o".into(),
        format!("backing_file={},backing_fmt=qcow2", backing.display()),
        overlay.display().to_string(),
        format!("{gib}G"),
    ]
}

/// Create a qcow2 overlay on top of the bundled preinstalled system image.
/// The base image is never written; all instance data lands in the overlay.
pub fn create_overlay(qemu_img: &Path, backing: &Path, overlay: &Path, gib: u32) -> Result<()> {
    if overlay.exists() {
        return Ok(()); // keep existing data
    }
    if let Some(p) = overlay.parent() {
        std::fs::create_dir_all(p)?;
    }
    let out = std::process::Command::new(qemu_img)
        .args(overlay_args(backing, overlay, gib))
        .output()
        .with_context(|| format!("running {}", qemu_img.display()))?;
    if !out.status.success() {
        bail!(
            "qemu-img overlay failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Locate qemu-img next to qemu-system-x86_64 or on PATH.
pub fn find_qemu_img(qemu: &Path) -> Option<std::path::PathBuf> {
    let name = if cfg!(target_os = "windows") {
        "qemu-img.exe"
    } else {
        "qemu-img"
    };
    if let Some(p) = qemu.parent().map(|d| d.join(name)) {
        if p.exists() {
            return Some(p);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join(name);
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    None
}

/// Bloat packages disabled by the game trim (conservative list: never touches
/// GMS/Play Services - games need them for login).
pub const GAME_TRIM_PACKAGES: &[&str] = &[
    "com.google.android.googlequicksearchbox", // Google search bar
    "com.google.android.feedback",
    "com.google.android.printservice.recommendation",
    "com.android.printspooler",
    "com.android.browser",
    "com.android.email",
    "com.android.calendar",
    "com.android.deskclock",
];

/// Apply the game trim + performance tunes through the ADB bridge.
pub fn apply_game_trim(adb: &AdbClient) -> Result<Vec<(String, String)>> {
    let pkgs: Vec<String> = GAME_TRIM_PACKAGES.iter().map(|s| s.to_string()).collect();
    Ok(adb.disable_packages(&pkgs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_sane() {
        let s = builtin_sources();
        assert!(s.len() >= 2);
        for src in s {
            assert!(src.url.starts_with("https://"));
            assert!(!src.name.is_empty());
        }
    }

    #[test]
    fn platform_tools_url_by_os() {
        let u = platform_tools_url();
        if cfg!(target_os = "windows") {
            assert!(u.ends_with("platform-tools-latest-windows.zip"));
        } else {
            assert!(u.ends_with("platform-tools-latest-linux.zip"));
        }
    }

    #[test]
    fn trim_list_safe() {
        // Must never disable GMS / Play Store - games need them.
        assert!(GAME_TRIM_PACKAGES.iter().all(|p| !p.contains("gms")));
        assert!(GAME_TRIM_PACKAGES.iter().all(|p| !p.contains("vending")));
        assert!(GAME_TRIM_PACKAGES.len() >= 5);
    }

    #[test]
    fn overlay_args_shape() {
        let args = overlay_args(
            std::path::Path::new("/opt/Engine02/image/base.qcow2"),
            std::path::Path::new("/data/inst/disk.img"),
            8,
        );
        let j = args.join(" ");
        assert!(j.contains("create -f qcow2"));
        assert!(j.contains("backing_file=/opt/Engine02/image/base.qcow2,backing_fmt=qcow2"));
        assert!(j.ends_with("8G"));
    }
}
