//! Engine02 headless CLI - CI smoke tests and power-user control.

use anyhow::Result;
use engine2_bridge::adb::{ensure_server_running, AdbClient};
use engine2_core::instance::{self, InstanceDirs};
use engine2_core::qemu::{self, OsKind};
use engine2_settings::AppSettings;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(|s| s.as_str()) {
        Some("doctor") => cmd_doctor(),
        Some("selftest") => cmd_selftest(),
        Some("start") => cmd_start(&args[1..]),
        Some("stop") => cmd_stop(&args[1..]),
        Some("status") => cmd_status(),
        Some("install") => cmd_install(&args[1..]),
        Some("shell") => cmd_shell(&args[1..]),
        Some("screenshot") => cmd_screenshot(&args[1..]),
        Some("trim") => cmd_trim(),
        _ => {
            print_help();
            0
        }
    };
    std::process::exit(code);
}

fn print_help() {
    println!("Engine02 - Rust Android emulator (CLI)");
    println!();
    println!("USAGE:");
    println!("  engine2-cli doctor                     environment report");
    println!("  engine2-cli selftest                   pure-logic integration checks (CI safe)");
    println!("  engine2-cli start [--name N] [--wait]  boot the instance VM");
    println!("  engine2-cli stop [--name N]            stop a VM started elsewhere");
    println!("  engine2-cli status                     pid + adb status");
    println!("  engine2-cli install <apk>              install an APK into the guest");
    println!("  engine2-cli shell <cmd...>             run a shell command in the guest");
    println!("  engine2-cli screenshot <out.png>       capture the guest screen");
    println!("  engine2-cli trim                       apply game trim + performance tunes");
}

fn load_settings() -> AppSettings {
    AppSettings::load()
}

fn instance_by_name(settings: &AppSettings, name: Option<&str>) -> engine2_core::InstanceConfig {
    match name {
        Some(n) => settings
            .instances
            .iter()
            .find(|i| i.name == n)
            .cloned()
            .unwrap_or_else(|| {
                eprintln!("instance {n} not found, using active");
                settings.active().clone()
            }),
        None => settings.active().clone(),
    }
}

fn adb_candidates(settings: &AppSettings) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(b) = engine2_core::Bundle::detect() {
        if let Some(a) = b.adb {
            v.push(a);
        }
    }
    if let Some(p) = &settings.adb_path {
        v.push(p.clone());
        let dir = engine2_core::paths::platform_tools_dir(&settings.data_root);
        let _ = dir;
    }
    let pt = engine2_core::paths::platform_tools_dir(&settings.data_root);
    v.push(pt.join(if cfg!(windows) { "adb.exe" } else { "adb" }));
    v
}

/// QEMU resolution order: all-in-one bundle -> explicit setting -> PATH.
fn resolve_qemu(settings: &AppSettings) -> Option<std::path::PathBuf> {
    if let Some(b) = engine2_core::Bundle::detect() {
        if b.qemu.is_some() {
            return b.qemu;
        }
    }
    qemu::find_qemu(settings.qemu_path.as_deref())
}

// ---------------------------------------------------------------------------

fn cmd_doctor() -> i32 {
    let settings = load_settings();
    println!("Engine02 doctor");
    println!("  os:            {}", engine2_core::hw::os_name());
    println!("  cpu cores:     {}", engine2_core::hw::cpu_count());
    if let Some(ram) = engine2_core::hw::total_ram_bytes() {
        println!("  host ram:      {:.1} GB", ram as f64 / 1073741824.0);
    }
    println!("  data root:     {}", settings.data_root.display());
    println!("  gpu:           {}", engine2_bridge::gpu::describe_gpu());
    if let Some(b) = engine2_core::Bundle::detect() {
        println!("  bundle:        {} (all-in-one)", b.root.display());
        println!(
            "    image:       {}",
            b.system_image
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "none".into())
        );
    } else {
        println!("  bundle:        none (using host-installed QEMU)");
    }

    match resolve_qemu(&settings) {
        Some(q) => {
            println!("  qemu:          {}", q.display());
            match engine2_bridge::perf::AccelInfo::detect(&q) {
                Ok(a) => println!(
                    "  accelerators:  {} (chosen: {}{})",
                    a.available.join(", "),
                    a.chosen,
                    if a.accelerated {
                        ", hardware"
                    } else {
                        ", TCG software (slow)"
                    }
                ),
                Err(e) => println!("  accelerators:  probe failed: {e}"),
            }
            let virgl = qemu::supports_device(&q, "virtio-gpu-gl");
            println!(
                "  virgl (gl):    {}",
                if virgl {
                    "available"
                } else {
                    "not in this QEMU build"
                }
            );
            println!(
                "  qemu-img:      {}",
                engine2_image::find_qemu_img(&q)
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "NOT FOUND".into())
            );
        }
        None => println!(
            "  qemu:          NOT FOUND (install qemu-system-x86_64 or set path in settings)"
        ),
    }

    match ensure_server_running(&adb_candidates(&settings)) {
        Ok(()) => {
            let adb = AdbClient::new("127.0.0.1:5555");
            match adb.devices() {
                Ok(d) => println!(
                    "  adb server:    up, devices: {}",
                    if d.is_empty() { "(none)" } else { "" }
                ),
                Err(e) => println!("  adb server:    up but devices failed: {e}"),
            }
        }
        Err(e) => println!("  adb server:    {e}"),
    }

    let cfg = instance_by_name(&settings, None);
    let dirs = instance::instance_dirs(&settings.data_root, &cfg.name);
    println!(
        "  instance:      {} (ram {} MB, {} cores)",
        cfg.name, cfg.ram_mb, cfg.cpu_cores
    );
    println!(
        "  disk:          {}",
        if dirs.disk.exists() {
            dirs.disk.display().to_string()
        } else {
            format!(
                "missing (will be created on first start: {})",
                dirs.disk.display()
            )
        }
    );
    match &cfg.installer_iso {
        Some(p) => {
            let path = PathBuf::from(p);
            println!(
                "  installer iso: {} ({})",
                path.display(),
                if path.exists() { "found" } else { "MISSING" }
            );
        }
        None => println!("  installer iso: not selected (Images tab / download)"),
    }
    if cfg!(target_os = "linux") {
        println!(
            "  /dev/kvm:      {}",
            if engine2_bridge::perf::kvm_dev_available() {
                "present"
            } else {
                "absent"
            }
        );
    }
    0
}

fn cmd_selftest() -> i32 {
    println!("Engine02 selftest");
    let mut pass = 0u32;
    let mut fail = 0u32;
    let mut check = |name: &str, r: Result<()>| match r {
        Ok(()) => {
            println!("  PASS {name}");
            pass += 1;
        }
        Err(e) => {
            println!("  FAIL {name}: {e:#}");
            fail += 1;
        }
    };

    // 1. settings roundtrip
    let path = std::env::temp_dir().join("engine2-selftest-settings.json");
    let _ = std::fs::remove_file(&path);
    check(
        "settings roundtrip",
        (|| {
            let mut s = AppSettings::load_from(&path);
            s.active_mut().ram_mb = 1536;
            s.save_to(&path)?;
            let back = AppSettings::load_from(&path);
            anyhow::ensure!(back.active().ram_mb == 1536, "ram mismatch");
            Ok(())
        })(),
    );

    // 2. qemu launch plan
    check(
        "qemu launch plan",
        (|| {
            let cfg = engine2_core::InstanceConfig::new_default("selftest");
            let plan = qemu::build_launch(
                &cfg,
                std::path::Path::new("/usr/bin/qemu-system-x86_64"),
                std::path::Path::new("/tmp/e2st/disk.img"),
                None,
                "kvm",
                true,
                OsKind::Linux,
                "raw",
                &[],
                Some("pa"),
            )?;
            let j = plan.args.join(" ");
            anyhow::ensure!(j.contains("-machine pc,accel=kvm"), "machine flag missing");
            anyhow::ensure!(
                j.contains("hostfwd=tcp:127.0.0.1:5555-:5555"),
                "adb forward missing"
            );
            anyhow::ensure!(j.contains("-vnc 127.0.0.1:1"), "vnc flag missing");
            Ok(())
        })(),
    );

    // 3. adb framing
    check(
        "adb framing",
        (|| {
            anyhow::ensure!(
                engine2_bridge::adb::frame_cmd("host:devices") == "000chost:devices",
                "hex framing wrong"
            );
            let d = engine2_bridge::adb::parse_devices("127.0.0.1:5555\tdevice\t\n");
            anyhow::ensure!(
                d.len() == 1 && d[0].0 == "127.0.0.1:5555",
                "parse_devices wrong"
            );
            Ok(())
        })(),
    );

    // 4. vnc pixel conversion
    check(
        "vnc pixel conversion",
        (|| {
            let out = engine2_bridge::vnc::bgrx_to_rgba(&[1, 2, 3, 0]);
            anyhow::ensure!(out == vec![3, 2, 1, 255], "bgrx->rgba wrong");
            Ok(())
        })(),
    );

    // 5. keymap
    check(
        "keymap builtins",
        (|| {
            let profiles = engine2_keymap::builtin_profiles();
            anyhow::ensure!(profiles.len() >= 2, "need at least two profiles");
            anyhow::ensure!(!profiles[0].resolve("KeyW").is_empty(), "KeyW unmapped");
            let cmds =
                engine2_keymap::action_to_adb(&engine2_keymap::Action::Tap { x: 10, y: 20 }, 0, 0);
            anyhow::ensure!(cmds == vec!["input tap 10 20"], "tap command wrong");
            Ok(())
        })(),
    );

    // 6. image manager constants
    check(
        "image sources + trim",
        (|| {
            anyhow::ensure!(
                engine2_image::builtin_sources().len() >= 2,
                "sources missing"
            );
            anyhow::ensure!(
                engine2_image::GAME_TRIM_PACKAGES.len() >= 5,
                "trim list too small"
            );
            anyhow::ensure!(
                !engine2_image::platform_tools_url().is_empty(),
                "url missing"
            );
            Ok(())
        })(),
    );

    let _ = std::fs::remove_file(&path);
    println!("selftest: {pass} passed, {fail} failed");
    if fail == 0 {
        0
    } else {
        1
    }
}

fn cmd_start(args: &[String]) -> i32 {
    let settings = load_settings();
    let mut name = None;
    let mut wait = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--name" => name = it.next().cloned(),
            "--wait" => wait = true,
            other => {
                eprintln!("unknown flag {other}");
                return 2;
            }
        }
    }
    let cfg = instance_by_name(&settings, name.as_deref());
    let Some(qemu) = resolve_qemu(&settings) else {
        eprintln!("qemu-system-x86_64 not found - see engine2-cli doctor");
        return 1;
    };
    let dirs = instance_dirs_for(&settings, &cfg);
    if let Err(e) = dirs.ensure() {
        eprintln!("dirs: {e}");
        return 1;
    }
    if !dirs.disk.exists() {
        match engine2_image::find_qemu_img(&qemu) {
            Some(qi) => {
                if let Err(e) = engine2_image::create_disk(&qi, &dirs.disk, cfg.disk_gib) {
                    eprintln!("disk: {e}");
                    return 1;
                }
            }
            None => {
                eprintln!("qemu-img not found; cannot create disk");
                return 1;
            }
        }
    }
    let accel = resolve_qemu(&settings)
        .and_then(|q| engine2_bridge::perf::AccelInfo::detect(&q).ok())
        .map(|a| a.chosen)
        .unwrap_or_else(|| "tcg".into());
    let iso = if cfg.installed || cfg.overlay_backed {
        None
    } else {
        cfg.installer_iso.as_ref().map(|p| PathBuf::from(p))
    };
    let bundle = engine2_core::Bundle::detect();
    let disk_fmt = if cfg.overlay_backed { "qcow2" } else { "raw" };
    let data_dirs: Vec<std::path::PathBuf> = bundle
        .as_ref()
        .map(|b| b.qemu_data_dirs.clone())
        .unwrap_or_default();
    let plan = match qemu::build_launch(
        &cfg,
        &qemu,
        &dirs.disk,
        iso.as_deref(),
        &accel,
        qemu::supports_device(&qemu, "virtio-gpu-gl"),
        qemu::detect_os(),
        disk_fmt,
        &data_dirs,
        if cfg.audio_enabled {
            engine2_bridge::audio::probe_backend(&qemu)
        } else {
            None
        }
        .as_deref(),
    ) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("plan: {e}");
            return 1;
        }
    };
    println!("{}", plan.cmdline());
    let spawn_env = bundle.as_ref().map(|b| b.spawn_env()).unwrap_or_default();
    match instance::start(&plan, &dirs, &cfg.name, &spawn_env) {
        Ok(vm) => {
            println!(
                "VM started: pid={} adb={} vnc={}",
                vm.pid,
                cfg.adb_serial(),
                cfg.vnc_port()
            );
            if wait {
                let adb = AdbClient::for_instance(&cfg);
                let _ = ensure_server_running(&adb_candidates(&settings));
                let _ = adb.connect_guest();
                match adb.wait_boot(std::time::Duration::from_secs(300)) {
                    Ok(true) => println!("boot completed"),
                    _ => {
                        eprintln!("boot did not complete in 300s");
                        return 1;
                    }
                }
            }
            0
        }
        Err(e) => {
            eprintln!("start failed: {e}");
            1
        }
    }
}

fn cmd_stop(args: &[String]) -> i32 {
    let settings = load_settings();
    let name = args
        .iter()
        .position(|a| a == "--name")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let cfg = instance_by_name(&settings, name.as_deref());
    let dirs = instance_dirs_for(&settings, &cfg);
    match instance::stop_by_pid_file(&dirs) {
        Ok(pid) => {
            println!("stopped pid {pid}");
            0
        }
        Err(e) => {
            eprintln!("stop failed: {e}");
            1
        }
    }
}

fn cmd_status() -> i32 {
    let settings = load_settings();
    for cfg in &settings.instances {
        let dirs = instance_dirs_for(&settings, cfg);
        match instance::status(&dirs) {
            Some((pid, true)) => println!("{}: RUNNING (pid {pid})", cfg.name),
            Some((pid, false)) => println!("{}: stale pid file ({pid})", cfg.name),
            None => println!("{}: stopped", cfg.name),
        }
    }
    0
}

fn with_adb<F: FnOnce(&AdbClient) -> Result<()>>(f: F) -> i32 {
    let settings = load_settings();
    let cfg = settings.active().clone();
    match ensure_server_running(&adb_candidates(&settings)) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    }
    let adb = AdbClient::for_instance(&cfg);
    let _ = adb.connect_guest();
    match f(&adb) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e:#}");
            1
        }
    }
}

fn cmd_install(args: &[String]) -> i32 {
    let Some(apk) = args.first() else {
        eprintln!("usage: engine2-cli install <apk>");
        return 2;
    };
    let path = PathBuf::from(apk);
    if !path.exists() {
        eprintln!("file not found: {}", path.display());
        return 1;
    }
    println!("installing {} ...", path.display());
    with_adb(|adb| {
        let out = adb.install_apk(&path)?;
        println!("{out}");
        Ok(())
    })
}

fn cmd_shell(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("usage: engine2-cli shell <cmd...>");
        return 2;
    }
    let cmd = args.join(" ");
    with_adb(|adb| {
        let out = adb.shell(&cmd)?;
        println!("{out}");
        Ok(())
    })
}

fn cmd_screenshot(args: &[String]) -> i32 {
    let out = args
        .first()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("engine2-shot.png"));
    with_adb(|adb| {
        let png = adb.screenshot_png()?;
        std::fs::write(&out, &png)?;
        println!("saved {}", out.display());
        Ok(())
    })
}

fn cmd_trim() -> i32 {
    println!("applying game trim + performance tunes...");
    with_adb(|adb| {
        for line in engine2_bridge::perf::apply_tunes(adb)? {
            println!("tune: {line}");
        }
        for (pkg, out) in engine2_image::apply_game_trim(adb)? {
            println!("trim: {pkg} -> {out}");
        }
        Ok(())
    })
}

// helper: build instance dirs from settings + cfg
fn instance_dirs_for(settings: &AppSettings, cfg: &engine2_core::InstanceConfig) -> InstanceDirs {
    instance::instance_dirs(&settings.data_root, &cfg.name)
}
