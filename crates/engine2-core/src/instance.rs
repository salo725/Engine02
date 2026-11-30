//! VM lifecycle: start, stop, status - via pid files so the CLI can control
//! VMs started by the GUI and vice versa.

use anyhow::{anyhow, bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub struct InstanceDirs {
    pub root: PathBuf,
    pub disk: PathBuf,
    pub pid_file: PathBuf,
    pub screenshots: PathBuf,
}

pub fn instance_dirs(root: &Path, name: &str) -> InstanceDirs {
    let r = crate::paths::instance_root(root, name);
    InstanceDirs {
        disk: r.join("disk.img"),
        pid_file: r.join("engine02.pid"),
        screenshots: r.join("screenshots"),
        root: r,
    }
}

impl InstanceDirs {
    pub fn ensure(&self) -> Result<()> {
        std::fs::create_dir_all(&self.root)?;
        std::fs::create_dir_all(&self.screenshots)?;
        Ok(())
    }
}

pub struct RunningVm {
    pub name: String,
    pub pid: u32,
    child: Option<Child>,
}

impl RunningVm {
    /// Stop this VM (kills the child we own).
    pub fn stop(&mut self) -> Result<()> {
        if let Some(c) = self.child.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
            self.child = None;
        }
        Ok(())
    }

    /// Take the stderr pipe of the QEMU process for background logging.
    pub fn take_stderr(&mut self) -> Option<std::process::ChildStderr> {
        self.child.as_mut()?.stderr.take()
    }
}

/// Spawn the QEMU process for a launch plan, writing a pid file.
/// `env` carries extra variables for bundled runtimes (e.g. LD_LIBRARY_PATH).
pub fn start(
    plan: &crate::qemu::LaunchPlan,
    dirs: &InstanceDirs,
    name: &str,
    env: &[(String, String)],
) -> Result<RunningVm> {
    dirs.ensure()?;
    let mut cmd = Command::new(&plan.program);
    cmd.args(&plan.args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn {}", plan.program.display()))?;
    let pid = child.id();
    std::fs::write(&dirs.pid_file, pid.to_string())?;
    Ok(RunningVm {
        name: name.to_string(),
        pid,
        child: Some(child),
    })
}

/// Read the pid file of an instance.
pub fn read_pid(dirs: &InstanceDirs) -> Option<u32> {
    std::fs::read_to_string(&dirs.pid_file)
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Is a pid alive right now?
pub fn pid_alive(pid: u32) -> bool {
    if cfg!(target_os = "windows") {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .map(|o| {
                let s = String::from_utf8_lossy(&o.stdout);
                s.contains(&pid.to_string())
            })
            .unwrap_or(false)
    } else {
        Path::new(&format!("/proc/{pid}")).exists()
    }
}

/// VM status for `engine2-cli status` / GUI: (pid, alive).
pub fn status(dirs: &InstanceDirs) -> Option<(u32, bool)> {
    let pid = read_pid(dirs)?;
    Some((pid, pid_alive(pid)))
}

/// Kill a VM started elsewhere (by pid file). Works for CLI-initiated stops.
pub fn stop_by_pid_file(dirs: &InstanceDirs) -> Result<u32> {
    let pid = read_pid(dirs).ok_or_else(|| anyhow!("no pid file for this instance"))?;
    if cfg!(target_os = "windows") {
        let st = Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .status()?;
        if !st.success() {
            bail!("taskkill returned non-zero for pid {pid}");
        }
    } else {
        let st = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status()?;
        if !st.success() {
            bail!("kill returned non-zero for pid {pid}");
        }
    }
    let _ = std::fs::remove_file(&dirs.pid_file);
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirs_layout() {
        let d = instance_dirs(Path::new("/tmp/e2test"), "inst");
        assert!(d.root.ends_with("instances/inst"));
        assert!(d.disk.ends_with("disk.img"));
        assert!(d.pid_file.ends_with("engine02.pid"));
    }
}
