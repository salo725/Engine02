//! Minimal, dependency-free host hardware probing.

use std::fs;

/// Number of logical CPUs on the host.
pub fn cpu_count() -> u32 {
    std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(2)
}

/// Total host RAM in bytes, when the platform exposes it cheaply.
pub fn total_ram_bytes() -> Option<u64> {
    if cfg!(target_os = "linux") {
        let s = fs::read_to_string("/proc/meminfo").ok()?;
        let line = s.lines().find(|l| l.starts_with("MemTotal:"))?;
        let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    } else {
        // Best-effort on Windows via PowerShell; used for warnings only.
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory",
            ])
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout);
        s.trim().parse::<u64>().ok()
    }
}

/// "linux" | "windows" | "other"
pub fn os_name() -> &'static str {
    if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "other"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sane_values() {
        assert!(cpu_count() >= 1);
        if let Some(b) = total_ram_bytes() {
            assert!(b > 256 * 1024 * 1024, "host RAM should be at least 256 MiB");
        }
        assert!(matches!(os_name(), "linux" | "windows" | "other"));
    }
}
