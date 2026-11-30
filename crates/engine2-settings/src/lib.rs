//! Engine02 settings persistence (JSON, atomic write, safe defaults).

use anyhow::{Context, Result};
use engine2_core::{GpuMode, InstanceConfig};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const SETTINGS_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    pub version: u32,
    pub data_root: PathBuf,
    /// Explicit qemu-system-x86_64 path (None = auto-detect).
    pub qemu_path: Option<PathBuf>,
    /// Explicit adb path (None = use platform-tools dir then PATH).
    pub adb_path: Option<PathBuf>,
    pub active_instance: usize,
    pub instances: Vec<InstanceConfig>,
    /// Selected keymap profile name.
    pub keymap_profile: String,
    /// "dark" | "light"
    pub ui_theme: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        let data_root = engine2_core::paths::default_data_root();
        Self {
            version: SETTINGS_VERSION,
            qemu_path: None,
            adb_path: None,
            active_instance: 0,
            instances: vec![InstanceConfig::new_default("engine02-01")],
            keymap_profile: "Generic Shooter (1280x720)".into(),
            ui_theme: "dark".into(),
            data_root,
        }
    }
}

impl AppSettings {
    pub fn settings_path() -> PathBuf {
        engine2_core::paths::config_file()
    }

    /// Load settings; missing or corrupt files yield defaults.
    pub fn load() -> Self {
        Self::load_from(&Self::settings_path())
    }

    pub fn load_from(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str::<AppSettings>(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Save atomically (write temp then rename).
    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::settings_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path).with_context(|| format!("saving {}", path.display()))?;
        Ok(())
    }

    pub fn active(&self) -> &InstanceConfig {
        self.instances
            .get(self.active_instance)
            .unwrap_or_else(|| self.instances.first().expect("at least one instance"))
    }

    pub fn active_mut(&mut self) -> &mut InstanceConfig {
        let i = self
            .active_instance
            .min(self.instances.len().saturating_sub(1));
        &mut self.instances[i]
    }

    /// Add an instance (clones the active one, new name, next free ports).
    pub fn add_instance(&mut self) -> String {
        let n = self.instances.len() + 1;
        let mut c = self.active().clone();
        c.name = format!("engine02-{n:02}");
        c.adb_port = 5555 + (self.instances.len() as u16) * 2;
        c.vnc_display = 1 + self.instances.len() as u16;
        c.installed = false;
        let name = c.name.clone();
        self.instances.push(c);
        self.active_instance = self.instances.len() - 1;
        name
    }

    /// The GpuMode of the active instance (helper for UI dropdowns).
    pub fn gpu_mode(&self) -> GpuMode {
        self.active().gpu_mode
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_via_temp_file() {
        let path = std::env::temp_dir().join("engine2-test-settings.json");
        let _ = std::fs::remove_file(&path);
        let mut s = AppSettings::load_from(&path);
        assert_eq!(s.instances.len(), 1);
        s.active_mut().ram_mb = 1536;
        s.active_mut().gpu_mode = GpuMode::Virtio2D;
        s.save_to(&path).unwrap();
        let back = AppSettings::load_from(&path);
        assert_eq!(back.active().ram_mb, 1536);
        assert_eq!(back.gpu_mode(), GpuMode::Virtio2D);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn add_instance_ports() {
        let mut s = AppSettings::default();
        s.add_instance();
        assert_eq!(s.instances[1].adb_port, 5557);
        assert_eq!(s.instances[1].vnc_display, 2);
        assert!(!s.instances[1].installed);
    }

    #[test]
    fn corrupt_file_yields_defaults() {
        let path = std::env::temp_dir().join("engine2-test-bad.json");
        std::fs::write(&path, "not json {").unwrap();
        let s = AppSettings::load_from(&path);
        assert_eq!(s.instances.len(), 1);
        let _ = std::fs::remove_file(&path);
    }
}
