//! Pure-Rust ADB client.
//!
//! Speaks the Android Debug Bridge *server* protocol directly over TCP
//! (default port 5037): `host:devices`, `host:transport:<serial>`,
//! `shell:<cmd>` and the file sync protocol (`SEND`/`DATA`/`DONE`/`RECV`).
//!
//! This means Engine02 can install APKs, tune the guest and drive input
//! without shelling out to an external `adb` binary (we only need the binary
//! once, to start the ADB server if none is running).

use anyhow::{anyhow, bail, Context, Result};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

pub const ADB_SERVER_PORT: u16 = 5037;
pub const GUEST_ADB_PORT: u16 = 5555;

/// Encode a smart-socket command the way the ADB wire protocol expects:
/// 4 hex digits of length followed by the payload.
pub fn frame_cmd(cmd: &str) -> String {
    format!("{:04x}{}", cmd.len(), cmd)
}

/// Parse the payload of `host:devices` into (serial, state) pairs.
pub fn parse_devices(payload: &str) -> Vec<(String, String)> {
    payload
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let serial = it.next()?.to_string();
            let state = it.next()?.to_string();
            Some((serial, state))
        })
        .collect()
}

#[derive(Clone)]
pub struct AdbClient {
    pub host: String,
    pub server_port: u16,
    pub serial: String,
}

impl AdbClient {
    pub fn new(serial: impl Into<String>) -> Self {
        Self {
            host: "127.0.0.1".into(),
            server_port: ADB_SERVER_PORT,
            serial: serial.into(),
        }
    }

    pub fn for_instance(cfg: &engine2_core::InstanceConfig) -> Self {
        Self::new(cfg.adb_serial())
    }

    fn stream(&self) -> Result<TcpStream> {
        let s = TcpStream::connect((self.host.as_str(), self.server_port)).with_context(|| {
            format!(
                "cannot reach ADB server on {}:{}",
                self.host, self.server_port
            )
        })?;
        let _ = s.set_nodelay(true);
        Ok(s)
    }

    /// Make sure an ADB server is reachable; try to start one via a binary
    /// from PATH or the bundled platform-tools if not.
    pub fn ensure_server(&self) -> Result<()> {
        ensure_server_running(&[])
    }

    /// Ask the ADB server to connect to our guest adbd (via the QEMU port forward).
    pub fn connect_guest(&self) -> Result<String> {
        let mut s = self.stream()?;
        Self::expect_okay(&mut s, &format!("host:connect:{}", self.serial))?;
        let payload = Self::read_payload(&mut s)?;
        Ok(String::from_utf8_lossy(&payload).into_owned())
    }

    /// Disconnect the ADB server from the guest.
    pub fn disconnect_guest(&self) -> Result<()> {
        let mut s = self.stream()?;
        Self::expect_okay(&mut s, &format!("host:disconnect:{}", self.serial))?;
        let _ = Self::read_payload(&mut s);
        Ok(())
    }

    pub fn devices(&self) -> Result<Vec<(String, String)>> {
        let mut s = self.stream()?;
        Self::expect_okay(&mut s, "host:devices")?;
        let payload = Self::read_payload(&mut s)?;
        Ok(parse_devices(&String::from_utf8_lossy(&payload)))
    }

    /// Open a fresh connection switched to our guest device.
    fn transport(&self) -> Result<TcpStream> {
        let mut s = self.stream()?;
        Self::expect_okay(&mut s, &format!("host:transport:{}", self.serial))?;
        Ok(s)
    }

    fn expect_okay(s: &mut TcpStream, cmd: &str) -> Result<()> {
        s.write_all(frame_cmd(cmd).as_bytes())?;
        let mut status = [0u8; 4];
        s.read_exact(&mut status)?;
        match &status {
            b"OKAY" => Ok(()),
            b"FAIL" => {
                let n = read_hex4(s)?;
                let mut buf = vec![0u8; n];
                s.read_exact(&mut buf)?;
                Err(anyhow!(
                    "adb FAIL for {cmd:?}: {}",
                    String::from_utf8_lossy(&buf)
                ))
            }
            other => Err(anyhow!("adb: unexpected status {other:?} for {cmd:?}")),
        }
    }

    fn read_payload(s: &mut TcpStream) -> Result<Vec<u8>> {
        let n = read_hex4(s)?;
        let mut buf = vec![0u8; n];
        s.read_exact(&mut buf)?;
        Ok(buf)
    }

    /// Run a one-shot shell command in the guest and return its output.
    pub fn shell(&self, cmd: &str) -> Result<String> {
        let mut s = self.transport()?;
        Self::expect_okay(&mut s, &format!("shell:{cmd}"))?;
        let out = read_until_eof(&mut s, Duration::from_secs(180))?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    pub fn getprop(&self, key: &str) -> Result<String> {
        Ok(self.shell(&format!("getprop {key}"))?.trim().to_string())
    }

    pub fn boot_completed(&self) -> Result<bool> {
        Ok(self.getprop("sys.boot_completed")? == "1")
    }

    /// Block until the guest finishes booting (polling sys.boot_completed).
    pub fn wait_boot(&self, timeout: Duration) -> Result<bool> {
        let start = std::time::Instant::now();
        while start.elapsed() < timeout {
            if self.boot_completed().unwrap_or(false) {
                return Ok(true);
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        Ok(false)
    }

    /// Push a local file into the guest using the ADB sync protocol.
    pub fn push(&self, local: &Path, remote: &str) -> Result<()> {
        let data = std::fs::read(local).with_context(|| format!("reading {}", local.display()))?;
        let mut s = self.transport()?;
        Self::expect_okay(&mut s, "sync:")?;

        // SEND: path\0 + mode(u32 LE, regular file 0100644)
        let mode: u32 = 0o100644;
        let mut payload = remote.as_bytes().to_vec();
        payload.push(0);
        payload.extend_from_slice(&mode.to_le_bytes());
        sync_msg(&mut s, b"SEND", &payload)?;

        for chunk in data.chunks(64 * 1024) {
            sync_msg(&mut s, b"DATA", chunk)?;
        }
        sync_msg(&mut s, b"DONE", &0u32.to_le_bytes())?;

        let mut id = [0u8; 4];
        s.read_exact(&mut id)?;
        if &id == b"FAIL" {
            let n = read_sync_len(&mut s)?;
            let mut buf = vec![0u8; n];
            s.read_exact(&mut buf)?;
            bail!("adb push FAIL: {}", String::from_utf8_lossy(&buf));
        } else if &id != b"OKAY" {
            bail!("adb push: unexpected sync reply {:?}", id);
        }
        Ok(())
    }

    /// Pull a remote file out of the guest using the ADB sync protocol.
    pub fn pull(&self, remote: &str) -> Result<Vec<u8>> {
        let mut s = self.transport()?;
        Self::expect_okay(&mut s, "sync:")?;
        let mut payload = remote.as_bytes().to_vec();
        payload.push(0);
        sync_msg(&mut s, b"RECV", &payload)?;

        let mut out = Vec::new();
        loop {
            let mut id = [0u8; 4];
            s.read_exact(&mut id)?;
            let n = read_sync_len(&mut s)?;
            match &id {
                b"DATA" => {
                    let mut buf = vec![0u8; n];
                    s.read_exact(&mut buf)?;
                    out.extend_from_slice(&buf);
                }
                b"DONE" => break,
                b"FAIL" => {
                    let mut buf = vec![0u8; n];
                    s.read_exact(&mut buf)?;
                    bail!("adb pull FAIL: {}", String::from_utf8_lossy(&buf));
                }
                _ => {
                    let mut buf = vec![0u8; n];
                    s.read_exact(&mut buf)?;
                }
            }
        }
        Ok(out)
    }

    /// Install an APK: push to /data/local/tmp then `pm install -r`.
    pub fn install_apk(&self, apk: &Path) -> Result<String> {
        let remote = "/data/local/tmp/engine02_install.apk";
        self.push(apk, remote)?;
        let out = self.shell(&format!("pm install -r {remote}"))?;
        let _ = self.shell(&format!("rm -f {remote}"));
        if out.contains("Success") {
            Ok(out.trim().to_string())
        } else {
            bail!("pm install failed: {}", out.trim())
        }
    }

    pub fn list_packages(&self) -> Result<Vec<String>> {
        let out = self.shell("pm list packages -3")?;
        Ok(out
            .lines()
            .filter_map(|l| l.strip_prefix("package:"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect())
    }

    pub fn uninstall(&self, package: &str) -> Result<String> {
        self.shell(&format!("pm uninstall --user 0 {package}"))
    }

    /// Disable well-known bloat packages (game trim).
    pub fn disable_packages(&self, packages: &[String]) -> Vec<(String, String)> {
        let mut results = Vec::new();
        for p in packages {
            let out = self
                .shell(&format!("pm disable-user --user 0 {p}"))
                .unwrap_or_else(|e| format!("error: {e}"));
            results.push((p.clone(), out.trim().to_string()));
        }
        results
    }

    // ---- input / UI control -------------------------------------------------

    pub fn tap(&self, x: i32, y: i32) -> Result<String> {
        self.shell(&format!("input tap {x} {y}"))
    }

    pub fn swipe(&self, x1: i32, y1: i32, x2: i32, y2: i32, dur_ms: u32) -> Result<String> {
        self.shell(&format!("input swipe {x1} {y1} {x2} {y2} {dur_ms}"))
    }

    pub fn keyevent(&self, code: i32) -> Result<String> {
        self.shell(&format!("input keyevent {code}"))
    }

    // ---- audio / haptics ----------------------------------------------------

    /// Set media volume (stream 3 = MUSIC) from 0..=100 percent.
    pub fn set_volume_percent(&self, percent: u8) -> Result<String> {
        let percent = percent.min(100);
        let idx = (percent as u32 * 15) / 100;
        // Try the modern interface first, fall back to the legacy one.
        let out = self
            .shell(&format!("media volume --stream 3 --set {idx}"))
            .or_else(|_| self.shell(&format!("cmd media_session volume --stream 3 --set {idx}")))?;
        Ok(out)
    }

    /// Best-effort vibration pulse (Android 12+ `cmd vibrator`).
    pub fn vibrate(&self, ms: u32) -> Result<String> {
        self.shell(&format!("cmd vibrator vibrate {ms}"))
    }

    /// Capture a PNG screenshot of the guest screen.
    pub fn screenshot_png(&self) -> Result<Vec<u8>> {
        self.shell("screencap -p /sdcard/engine02_shot.png")?;
        let png = self.pull("/sdcard/engine02_shot.png")?;
        let _ = self.shell("rm -f /sdcard/engine02_shot.png");
        Ok(png)
    }
}

/// Ensure an ADB server is running on port 5037, trying the provided
/// candidate binaries (e.g. the downloaded platform-tools adb) before PATH.
pub fn ensure_server_running(candidate_bins: &[std::path::PathBuf]) -> Result<()> {
    if TcpStream::connect(("127.0.0.1", ADB_SERVER_PORT)).is_ok() {
        return Ok(());
    }
    for bin in candidate_bins {
        if bin.exists() {
            let _ = std::process::Command::new(bin).arg("start-server").output();
            if TcpStream::connect(("127.0.0.1", ADB_SERVER_PORT)).is_ok() {
                return Ok(());
            }
        }
    }
    let path_bin = if cfg!(target_os = "windows") {
        "adb.exe"
    } else {
        "adb"
    };
    let _ = std::process::Command::new(path_bin)
        .arg("start-server")
        .output();
    if TcpStream::connect(("127.0.0.1", ADB_SERVER_PORT)).is_ok() {
        Ok(())
    } else {
        bail!(
            "no ADB server on port {ADB_SERVER_PORT} and no adb binary found (download platform-tools from the Images tab)"
        );
    }
}

fn read_hex4(s: &mut TcpStream) -> Result<usize> {
    let mut b = [0u8; 4];
    s.read_exact(&mut b)?;
    let t = std::str::from_utf8(&b)?;
    usize::from_str_radix(t, 16).map_err(|e| anyhow!("bad adb hex length {t:?}: {e}"))
}

fn read_sync_len(s: &mut TcpStream) -> Result<usize> {
    let mut b = [0u8; 4];
    s.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b) as usize)
}

fn sync_msg(s: &mut TcpStream, id: &[u8; 4], payload: &[u8]) -> Result<()> {
    s.write_all(id)?;
    s.write_all(&(payload.len() as u32).to_le_bytes())?;
    s.write_all(payload)?;
    Ok(())
}

fn read_until_eof(s: &mut TcpStream, idle_timeout: Duration) -> Result<Vec<u8>> {
    let _ = s.set_read_timeout(Some(idle_timeout));
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                break
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing() {
        assert_eq!(frame_cmd("host:devices"), "000chost:devices");
        assert_eq!(frame_cmd("shell:ls"), "0008shell:ls");
    }

    #[test]
    fn device_parsing() {
        let sample = "emulator-5554\tdevice\tproduct:sdk_gphone\n127.0.0.1:5555\tdevice\t\n\n";
        let d = parse_devices(sample);
        assert_eq!(d[0], ("emulator-5554".into(), "device".into()));
        assert_eq!(d[1], ("127.0.0.1:5555".into(), "device".into()));
    }
}
