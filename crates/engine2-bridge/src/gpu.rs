//! Host GPU vendor detection - Intel / AMD / NVIDIA all supported.
//!
//! The vendor determines which QEMU graphics backend Engine02 recommends
//! (virgl host-GL acceleration where available, plain virtio-gpu otherwise).

use std::fs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuVendor {
    Intel,
    Amd,
    Nvidia,
    Other,
    Unknown,
}

impl GpuVendor {
    pub fn as_str(&self) -> &'static str {
        match self {
            GpuVendor::Intel => "Intel",
            GpuVendor::Amd => "AMD",
            GpuVendor::Nvidia => "NVIDIA",
            GpuVendor::Other => "Other",
            GpuVendor::Unknown => "Unknown",
        }
    }
}

/// Detect the primary GPU vendor on the host.
pub fn detect_gpu_vendor() -> GpuVendor {
    if cfg!(target_os = "windows") {
        detect_windows()
    } else {
        detect_linux()
    }
}

fn classify(text: &str) -> GpuVendor {
    let t = text.to_ascii_lowercase();
    if t.contains("nvidia") || t.contains("geforce") || t.contains("quadro") {
        GpuVendor::Nvidia
    } else if t.contains("amd") || t.contains("radeon") || t.contains("ati ") {
        GpuVendor::Amd
    } else if t.contains("intel") || t.contains("arc ") {
        GpuVendor::Intel
    } else if !t.trim().is_empty() {
        GpuVendor::Other
    } else {
        GpuVendor::Unknown
    }
}

fn detect_linux() -> GpuVendor {
    // Preferred: sysfs vendor IDs on DRM cards (0x8086 Intel, 0x1002 AMD, 0x10de NVIDIA).
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        for e in entries.flatten() {
            let vendor_path = e.path().join("device").join("vendor");
            if let Ok(v) = fs::read_to_string(&vendor_path) {
                let v = v.trim().to_ascii_lowercase();
                return match v.as_str() {
                    "0x8086" => GpuVendor::Intel,
                    "0x1002" | "0x1022" => GpuVendor::Amd,
                    "0x10de" => GpuVendor::Nvidia,
                    _ => GpuVendor::Unknown,
                };
            }
        }
    }
    // Fallback: lspci if present.
    if let Ok(out) = std::process::Command::new("lspci").output() {
        let s = String::from_utf8_lossy(&out.stdout);
        // Skip 3D-controller-less lines: check VGA/3D controller lines.
        for line in s.lines() {
            if line.contains("VGA compatible controller") || line.contains("3D controller") {
                return classify(line);
            }
        }
    }
    GpuVendor::Unknown
}

fn detect_windows() -> GpuVendor {
    let out = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "(Get-CimInstance Win32_VideoController).Name",
        ])
        .output();
    if let Ok(o) = out {
        return classify(&String::from_utf8_lossy(&o.stdout));
    }
    GpuVendor::Unknown
}

/// Human-readable GPU description (first line of the detected adapter).
pub fn describe_gpu() -> String {
    if cfg!(target_os = "windows") {
        if let Ok(o) = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-CimInstance Win32_VideoController).Name",
            ])
            .output()
        {
            let s = String::from_utf8_lossy(&o.stdout);
            let line = s.lines().next().unwrap_or("").trim().to_string();
            if !line.is_empty() {
                return line;
            }
        }
    }
    format!("{} GPU", detect_gpu_vendor().as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification() {
        assert_eq!(classify("NVIDIA GeForce RTX 3050"), GpuVendor::Nvidia);
        assert_eq!(classify("AMD Radeon(TM) Graphics"), GpuVendor::Amd);
        assert_eq!(classify("Intel(R) UHD Graphics 620"), GpuVendor::Intel);
        assert_eq!(classify("Generic Display Adapter"), GpuVendor::Other);
        assert_eq!(classify(""), GpuVendor::Unknown);
    }
}
