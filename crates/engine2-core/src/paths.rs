//! Default filesystem layout for Engine02 data.
//!
//! ```text
//! <data_root>/
//!   instances/<name>/disk.img          sparse guest disk
//!   instances/<name>/engine02.pid      pid of the running QEMU process
//!   instances/<name>/screenshots/      ADB screencaps
//!   cache/downloads/                   ISOs, zips
//!   tools/platform-tools/              extracted adb binaries
//!   profiles/                          user keymap profiles (JSON)
//!   settings.json                      handled by engine2-settings
//! ```

use std::path::PathBuf;

pub fn default_data_root() -> PathBuf {
    if let Some(d) = dirs::data_dir() {
        d.join("engine2")
    } else if let Some(h) = dirs::home_dir() {
        h.join(".engine2")
    } else {
        PathBuf::from(".engine2")
    }
}

pub fn config_file() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(default_data_root)
        .join("engine2")
        .join("settings.json")
}

pub fn cache_dir(root: &std::path::Path) -> PathBuf {
    root.join("cache").join("downloads")
}

pub fn tools_dir(root: &std::path::Path) -> PathBuf {
    root.join("tools")
}

pub fn platform_tools_dir(root: &std::path::Path) -> PathBuf {
    tools_dir(root).join("platform-tools")
}

pub fn profiles_dir(root: &std::path::Path) -> PathBuf {
    root.join("profiles")
}

pub fn instance_root(root: &std::path::Path, name: &str) -> PathBuf {
    root.join("instances").join(name)
}

pub fn screenshots_dir(root: &std::path::Path, name: &str) -> PathBuf {
    instance_root(root, name).join("screenshots")
}
