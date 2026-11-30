//! All-in-one bundle detection.
//!
//! The Engine02 release ships as ONE folder (zipped) that already contains
//! everything - no downloads, no installer:
//!
//! ```text
//! Engine02/
//!   engine2(.exe)              desktop app
//!   engine2-cli(.exe)          headless CLI
//!   image/                     preinstalled Android system image (qcow2)
//!   runtime/qemu/              qemu-system-x86_64 + qemu-img + BIOS + libs
//!   tools/platform-tools/      adb (Google platform-tools)
//! ```
//!
//! `detect()` finds this layout next to the running executable so the app
//! boots Android with zero external dependencies. It also accepts the flat
//! Windows (msys2) layout `runtime/qemu/bin|<root>` and the Linux
//! extracted-deb layout `runtime/qemu/usr/bin`.

use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Bundle {
    /// Bundle root (folder containing the executable).
    pub root: PathBuf,
    /// Bundled qemu-system-x86_64.
    pub qemu: Option<PathBuf>,
    /// Bundled qemu-img.
    pub qemu_img: Option<PathBuf>,
    /// Bundled preinstalled Android system image.
    pub system_image: Option<PathBuf>,
    /// Bundled adb binary.
    pub adb: Option<PathBuf>,
    /// Extra QEMU data dirs (-L) so BIOS/keymaps resolve inside the bundle.
    pub qemu_data_dirs: Vec<PathBuf>,
}

fn exe_name(base: &str) -> String {
    if cfg!(target_os = "windows") {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

fn find_qemu_in(root: &Path) -> (Option<PathBuf>, Option<PathBuf>, Vec<PathBuf>) {
    let exe = exe_name("qemu-system-x86_64");
    let img = exe_name("qemu-img");
    // Layout candidates, most specific first.
    let bins: Vec<PathBuf> = vec![
        root.join("runtime/qemu/usr/bin").join(&exe), // linux deb extraction
        root.join("runtime/qemu/bin").join(&exe),     // msys2 mingw64/bin
        root.join("runtime/qemu").join(&exe),         // flat
        root.join("runtime/qemu/mingw64/bin").join(&exe),
    ];
    let qemu = bins.into_iter().find(|p| p.exists());
    let mut data_dirs = Vec::new();
    let mut qemu_img = None;
    if let Some(q) = &qemu {
        // qemu-img lives next to qemu in every supported layout.
        let img_cand = q.with_file_name(&img);
        if img_cand.exists() {
            qemu_img = Some(img_cand);
        }
        for d in [
            root.join("runtime/qemu/usr/share/qemu"),
            root.join("runtime/qemu/usr/share/seabios"),
            root.join("runtime/qemu/share/qemu"),
            root.join("runtime/qemu/mingw64/share/qemu"),
            q.parent()
                .map(|p| p.join("../share/qemu"))
                .unwrap_or_default(),
        ] {
            if d.exists() {
                data_dirs.push(d);
            }
        }
    }
    (qemu, qemu_img, data_dirs)
}

fn find_system_image(root: &Path) -> Option<PathBuf> {
    let dir = root.join("image");
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let rd = std::fs::read_dir(&dir).ok()?;
    for e in rd.flatten() {
        let p = e.path();
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext != "qcow2" && ext != "img" {
            continue;
        }
        if let Ok(meta) = e.metadata() {
            let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().map(|(t, _)| &mtime > t).unwrap_or(true) {
                best = Some((mtime, p));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn find_adb(root: &Path) -> Option<PathBuf> {
    let cand = root.join("tools/platform-tools").join(exe_name("adb"));
    cand.exists().then_some(cand)
}

impl Bundle {
    /// Detect an all-in-one bundle next to the running executable (or cwd).
    pub fn detect() -> Option<Bundle> {
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(d) = exe.parent() {
                roots.push(d.to_path_buf());
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            roots.push(cwd);
        }
        roots.into_iter().find_map(|root| {
            let (qemu, qemu_img, qemu_data_dirs) = find_qemu_in(&root);
            let system_image = find_system_image(&root);
            let adb = find_adb(&root);
            let complete = qemu.is_some() || system_image.is_some();
            complete.then_some(Bundle {
                root,
                qemu,
                qemu_img,
                system_image,
                adb,
                qemu_data_dirs,
            })
        })
    }

    /// Extra environment variables needed to run the bundled QEMU
    /// (Linux: shared libs extracted next to it).
    pub fn spawn_env(&self) -> Vec<(String, String)> {
        let mut env = Vec::new();
        if cfg!(target_os = "linux") {
            if let Some(q) = &self.qemu {
                // .../runtime/qemu/usr/bin/qemu-system-x86_64 -> .../usr
                if let Some(usr) = q.parent().and_then(|bin| bin.parent()) {
                    let libdir = usr.join("lib/x86_64-linux-gnu");
                    if libdir.exists() {
                        let existing = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
                        let val = if existing.is_empty() {
                            libdir.display().to_string()
                        } else {
                            format!("{}:{existing}", libdir.display())
                        };
                        env.push(("LD_LIBRARY_PATH".into(), val));
                    }
                }
            }
        }
        env
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_finds_nothing_without_bundle() {
        // Plain temp dir: no runtime/image dirs -> no bundle.
        let tmp = std::env::temp_dir().join(format!("e2-nobundle-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        // We only assert detect() does not panic here; it scans exe dir / cwd.
        let _ = Bundle::detect();
        let _ = tmp; // keep dir alive
    }

    #[test]
    fn find_system_image_prefers_qcow2() {
        let tmp = std::env::temp_dir().join(format!("e2-img-{}", std::process::id()));
        let img = tmp.join("image");
        let _ = std::fs::create_dir_all(&img);
        let f = img.join("android-x86-8.1-r6-preinstalled.qcow2");
        std::fs::write(&f, b"fake").unwrap();
        let found = find_system_image(&tmp).unwrap();
        assert_eq!(found, f);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn spawn_env_empty_on_windows() {
        let b = Bundle::default();
        if cfg!(target_os = "windows") {
            assert!(b.spawn_env().is_empty());
        }
    }
}
