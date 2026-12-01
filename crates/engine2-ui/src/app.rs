//! Engine02 application state and lifecycle.

use eframe::egui;
use engine2_bridge::adb::{ensure_server_running, AdbClient};
use engine2_bridge::perf::AccelInfo;
use engine2_bridge::vnc::{self, ToVnc, VncHandle};
use engine2_core::instance::{self, InstanceDirs};
use engine2_core::qemu;
use engine2_keymap::{action_to_adb, Profile};
use engine2_settings::AppSettings;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

#[derive(PartialEq, Clone, Copy)]
pub enum Tab {
    Screen,
    Apps,
    Keymap,
    Images,
    Settings,
    Logs,
}

pub const TABS: [(Tab, &str); 6] = [
    (Tab::Screen, "Screen"),
    (Tab::Apps, "Apps"),
    (Tab::Keymap, "Keymap"),
    (Tab::Images, "Images"),
    (Tab::Settings, "Settings"),
    (Tab::Logs, "Logs"),
];

/// Messages from image-manager worker threads to the UI thread.
pub enum ImgMsg {
    /// Installer ISO ready at this path.
    IsoReady(PathBuf),
    /// Platform-tools installed (adb path) or failed with a message.
    ToolsDone(Result<PathBuf, String>),
}

pub struct Engine2App {
    pub settings: AppSettings,
    pub tab: Tab,
    pub logs: Vec<String>,
    pub log_tx: Sender<String>,
    pub log_rx: Receiver<String>,

    // VM lifecycle
    pub vm: Option<instance::RunningVm>,
    pub boot_done: Arc<AtomicBool>,

    // VNC screen
    pub vnc: Option<VncHandle>,
    pub vnc_stop: Option<Arc<AtomicBool>>,
    pub texture: Option<egui::TextureHandle>,
    pub screen_rect: egui::Rect,
    pub pointer_mask: u8,

    // Keymap input state
    pub profiles: Vec<Profile>,
    pub profile_sel: usize,
    pub keymap_enabled: bool,
    pub holds: HashMap<String, Arc<AtomicBool>>,
    pub look_active: bool,
    pub look_last: Option<egui::Pos2>,
    pub look_accum: (i32, i32),

    // ADB tasks
    pub adb_busy: Arc<AtomicBool>,
    pub packages: Arc<Mutex<Option<Vec<String>>>>,
    pub install_path: String,

    // Keymap draft (add-mapping form)
    pub draft_trigger: String,
    pub draft_kind: usize,
    pub draft_xy: [i32; 4],
    pub draft_dur: u32,
    pub draft_keycode: i32,

    // Image manager
    pub download: Arc<Mutex<Option<(String, u64, u64)>>>,
    pub expected_sha: String,
    pub img_tx: Sender<ImgMsg>,
    pub img_rx: Receiver<ImgMsg>,

    // Environment detection cache
    pub qemu_found: Option<PathBuf>,
    pub accel: Option<AccelInfo>,
    pub gpu: String,
    pub audio_backend: Option<String>,
    pub save_msg: String,

    // All-in-one bundle (exe + Android image + QEMU runtime + adb)
    pub bundle: Option<engine2_core::Bundle>,
    pub fullscreen: bool,
}

/// Thread-side logging: mirror to stderr (CI captures it) and feed the UI log.
fn tlog(log: &Sender<String>, msg: String) {
    eprintln!("[engine2] {}", msg);
    let _ = log.send(msg);
}

impl Engine2App {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let mut settings = AppSettings::load();
        let mut profiles = engine2_keymap::builtin_profiles();
        let user_profiles =
            engine2_keymap::load_profiles(&engine2_core::paths::profiles_dir(&settings.data_root));
        for p in user_profiles {
            if !profiles.iter().any(|x| x.name == p.name) {
                profiles.push(p);
            }
        }
        let profile_sel = profiles
            .iter()
            .position(|p| p.name == settings.keymap_profile)
            .unwrap_or(0);

        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let (itx, irx) = std::sync::mpsc::channel::<ImgMsg>();

        // All-in-one bundle first: exe + image + runtime + tools ship together.
        let bundle = engine2_core::Bundle::detect();
        if let Some(b) = &bundle {
            let _ = tx.send(format!("All-in-one bundle detected: {}", b.root.display()));
            if let Some(img) = &b.system_image {
                let _ = tx.send(format!(
                    "Integrated Android system image: {} (no download needed)",
                    img.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
            if let Some(q) = &b.qemu {
                let _ = tx.send(format!("Bundled QEMU runtime: {}", q.display()));
            }
            if let Some(a) = &b.adb {
                let _ = tx.send(format!("Bundled adb: {}", a.display()));
            }
        }

        // Prefer the bundled QEMU, then an explicit path, then PATH.
        let qemu_found = match &bundle {
            Some(b) if b.qemu.is_some() => b.qemu.clone(),
            _ => qemu::find_qemu(settings.qemu_path.as_deref()),
        };
        let accel = qemu_found
            .as_deref()
            .and_then(|q| AccelInfo::detect(q).ok());
        let gpu = engine2_bridge::gpu::describe_gpu();
        let audio_backend = qemu_found
            .as_deref()
            .and_then(engine2_bridge::audio::probe_backend);

        // Wire bundled adb so the ADB server starts without extra downloads.
        if let Some(a) = bundle.as_ref().and_then(|b| b.adb.clone()) {
            if settings.adb_path.is_none() {
                settings.adb_path = Some(a);
            }
        }

        let _ = tx.send(format!(
            "Engine02 starting | data root: {}",
            settings.data_root.display()
        ));
        match &qemu_found {
            Some(p) => {
                let _ = tx.send(format!("QEMU found: {}", p.display()));
            }
            None => {
                let _ = tx.send(
                    "QEMU NOT FOUND - install qemu-system-x86_64 or set the path in Settings"
                        .into(),
                );
            }
        }
        if let Some(a) = &accel {
            let _ = tx.send(format!(
                "Acceleration: {} (available: {})",
                a.chosen,
                a.available.join(", ")
            ));
        }
        let _ = tx.send(format!("Host GPU: {gpu}"));

        Self {
            settings,
            tab: Tab::Screen,
            logs: Vec::new(),
            log_tx: tx,
            log_rx: rx,
            vm: None,
            boot_done: Arc::new(AtomicBool::new(false)),
            vnc: None,
            vnc_stop: None,
            texture: None,
            screen_rect: egui::Rect::NOTHING,
            pointer_mask: 0,
            profiles,
            profile_sel,
            keymap_enabled: true,
            holds: HashMap::new(),
            look_active: false,
            look_last: None,
            look_accum: (0, 0),
            adb_busy: Arc::new(AtomicBool::new(false)),
            packages: Arc::new(Mutex::new(None)),
            install_path: String::new(),
            draft_trigger: String::new(),
            draft_kind: 0,
            draft_xy: [640, 360, 640, 360],
            draft_dur: 120,
            draft_keycode: 4,
            download: Arc::new(Mutex::new(None)),
            expected_sha: String::new(),
            img_tx: itx,
            img_rx: irx,
            qemu_found,
            accel,
            gpu,
            audio_backend,
            save_msg: String::new(),
            bundle,
            fullscreen: false,
        }
    }

    pub fn log(&self, msg: impl Into<String>) {
        let m = msg.into();
        // Mirror to stderr so headless/CI runs capture diagnostics in files.
        eprintln!("[engine2] {}", m);
        let _ = self.log_tx.send(m);
    }

    pub fn vm_running(&self) -> bool {
        self.vm.is_some()
    }

    pub fn booted(&self) -> bool {
        self.vm_running() && self.boot_done.load(Ordering::Relaxed)
    }

    // ------------------------------------------------------------------
    // VM lifecycle
    // ------------------------------------------------------------------

    pub fn start_vm(&mut self) {
        if self.vm_running() {
            return;
        }
        // Bundled QEMU wins; fall back to detected/system QEMU.
        let Some(qemu) = self
            .bundle
            .as_ref()
            .and_then(|b| b.qemu.clone())
            .or_else(|| self.qemu_found.clone())
        else {
            self.log("Cannot start: QEMU not found (see Settings tab)");
            return;
        };
        let mut cfg = self.settings.active().clone();
        let dirs: InstanceDirs = instance::instance_dirs(&self.settings.data_root, &cfg.name);
        if let Err(e) = dirs.ensure() {
            self.log(format!("Cannot create instance dirs: {e}"));
            return;
        }

        // Disk strategy:
        //   1) existing instance disk (raw installed disk or bundle overlay)
        //   2) copy-on-write overlay on top of the bundled preinstalled image
        //   3) fresh raw disk for the guided ISO install
        let mut disk_fmt = "raw";
        if !dirs.disk.exists() {
            let bundle_img = self.bundle.as_ref().and_then(|b| b.system_image.clone());
            if let Some(base) = bundle_img {
                let qemu_img = self
                    .bundle
                    .as_ref()
                    .and_then(|b| b.qemu_img.clone())
                    .or_else(|| engine2_image::find_qemu_img(&qemu));
                let Some(qi) = qemu_img else {
                    self.log("qemu-img not found; cannot create the bundle overlay disk");
                    return;
                };
                match engine2_image::create_overlay(&qi, &base, &dirs.disk, 8) {
                    Ok(()) => {
                        disk_fmt = "qcow2";
                        self.settings.active_mut().overlay_backed = true;
                        let _ = self.settings.save();
                        // Keep the local clone in sync (it was taken before
                        // the overlay existed) so the ISO check passes.
                        cfg.overlay_backed = true;
                        self.log(format!(
                            "Created copy-on-write overlay over bundled image: {}",
                            dirs.disk.display()
                        ));
                    }
                    Err(e) => {
                        self.log(format!("Overlay creation failed: {e}"));
                        return;
                    }
                }
            } else {
                match engine2_image::find_qemu_img(&qemu) {
                    Some(qi) => match engine2_image::create_disk(&qi, &dirs.disk, cfg.disk_gib) {
                        Ok(()) => self.log(format!(
                            "Created {} GiB sparse disk: {}",
                            cfg.disk_gib,
                            dirs.disk.display()
                        )),
                        Err(e) => {
                            self.log(format!("Disk creation failed: {e}"));
                            return;
                        }
                    },
                    None => {
                        self.log(
                            "qemu-img not found next to qemu-system-x86_64; cannot create disk",
                        );
                        return;
                    }
                }
            }
        }
        if cfg.overlay_backed {
            disk_fmt = "qcow2";
        }

        // An existing disk boots directly; a fresh disk needs the guided ISO.
        let booted_from_disk = cfg.installed || cfg.overlay_backed;
        let iso = if booted_from_disk {
            None
        } else {
            match &cfg.installer_iso {
                Some(p) if !p.is_empty() => {
                    let path = PathBuf::from(p);
                    if !path.exists() {
                        self.log(format!("Installer ISO missing: {}", path.display()));
                        return;
                    }
                    Some(path)
                }
                _ => {
                    self.log(
                        "First boot needs an installer ISO - download one in the Images tab (guided install)",
                    );
                    return;
                }
            }
        };

        let accel = self
            .accel
            .as_ref()
            .map(|a| a.chosen.clone())
            .unwrap_or_else(|| "tcg".to_string());
        let virgl = qemu::supports_device(&qemu, "virtio-gpu-gl");
        let data_dirs: Vec<PathBuf> = self
            .bundle
            .as_ref()
            .map(|b| b.qemu_data_dirs.clone())
            .unwrap_or_default();
        let plan = match qemu::build_launch(
            &cfg,
            &qemu,
            &dirs.disk,
            iso.as_deref(),
            &accel,
            virgl,
            qemu::detect_os(),
            disk_fmt,
            &data_dirs,
            if cfg.audio_enabled {
                self.audio_backend.as_deref()
            } else {
                None
            },
        ) {
            Ok(p) => p,
            Err(e) => {
                self.log(format!("Launch plan failed: {e}"));
                return;
            }
        };
        self.log(format!("Launching: {}", plan.cmdline()));

        let spawn_env = self
            .bundle
            .as_ref()
            .map(|b| b.spawn_env())
            .unwrap_or_default();
        match instance::start(&plan, &dirs, &cfg.name, &spawn_env) {
            Ok(mut vm) => {
                // Pipe QEMU stderr into the log.
                if let Some(stderr) = vm.take_stderr() {
                    let log = self.log_tx.clone();
                    std::thread::spawn(move || {
                        use std::io::BufRead;
                        let reader = std::io::BufReader::new(stderr);
                        for line in reader.lines().flatten() {
                            tlog(&log, format!("qemu: {line}"));
                        }
                    });
                }
                self.vm = Some(vm);
                self.boot_done = Arc::new(AtomicBool::new(false));
                self.log(format!(
                    "VM started (pid {}), ADB {} , VNC 127.0.0.1:{}",
                    self.vm.as_ref().unwrap().pid,
                    cfg.adb_serial(),
                    cfg.vnc_port()
                ));

                // Embedded guest screen.
                let stop = Arc::new(AtomicBool::new(false));
                self.vnc_stop = Some(stop.clone());
                self.vnc = Some(vnc::spawn(
                    format!("127.0.0.1:{}", cfg.vnc_port()),
                    self.log_tx.clone(),
                    stop,
                ));

                // Boot watcher: adb connect + sys.boot_completed polling.
                let boot_flag = self.boot_done.clone();
                let log = self.log_tx.clone();
                let adb_bins = self
                    .bundle
                    .as_ref()
                    .and_then(|b| b.adb.clone())
                    .into_iter()
                    .chain(self.settings.adb_path.clone())
                    .collect::<Vec<_>>();
                std::thread::spawn(move || {
                    let adb = AdbClient::for_instance(&cfg);
                    match ensure_server_running(&adb_bins) {
                        Ok(()) => {
                            tlog(&log, "ADB server reachable".into());
                            match adb.connect_guest() {
                                Ok(m) => {
                                    tlog(&log, format!("ADB connect: {}", m.trim()));
                                }
                                Err(e) => {
                                    tlog(
                                        &log,
                                        format!("ADB connect failed (retrying during boot): {e}"),
                                    );
                                }
                            }
                            match adb.wait_boot(std::time::Duration::from_secs(900)) {
                                Ok(true) => {
                                    boot_flag.store(true, Ordering::Relaxed);
                                    tlog(&log, "Guest boot completed".into());
                                    // Apply volume after boot.
                                    let _ = adb.set_volume_percent(cfg.audio_volume);
                                }
                                Ok(false) => {
                                    tlog(&log, "Guest boot timeout (900s)".into());
                                }
                                Err(e) => {
                                    tlog(&log, format!("Boot watcher error: {e}"));
                                }
                            }
                        }
                        Err(e) => {
                            tlog(&log, format!("ADB: {e}"));
                        }
                    }
                });
            }
            Err(e) => {
                self.log(format!("Failed to start VM: {e}"));
            }
        }
    }

    pub fn stop_vm(&mut self) {
        if let Some(stop) = &self.vnc_stop {
            stop.store(true, Ordering::Relaxed);
        }
        self.vnc_stop = None;
        self.vnc = None;
        self.texture = None;
        for (_, flag) in self.holds.drain() {
            flag.store(true, Ordering::Relaxed);
        }
        let pid = self.vm.as_ref().map(|v| v.pid);
        if let Some(vm) = self.vm.as_mut() {
            let _ = vm.stop();
        }
        self.vm = None;
        self.boot_done.store(false, Ordering::Relaxed);
        self.pointer_mask = 0;
        self.look_active = false;
        if let Some(pid) = pid {
            self.log(format!("VM stopped (pid {pid})"));
        }
    }

    // ------------------------------------------------------------------
    // ADB task runner (one-shot, serialized)
    // ------------------------------------------------------------------

    pub fn adb_task(&mut self, f: impl FnOnce(&AdbClient) -> String + Send + 'static) {
        if self.adb_busy.load(Ordering::Relaxed) {
            self.log("ADB busy - previous task still running");
            return;
        }
        if !self.booted() {
            self.log("Guest is not booted yet");
            return;
        }
        self.adb_busy.store(true, Ordering::Relaxed);
        let log = self.log_tx.clone();
        let busy = self.adb_busy.clone();
        let cfg = self.settings.active().clone();
        std::thread::spawn(move || {
            let adb = AdbClient::for_instance(&cfg);
            let msg = f(&adb);
            tlog(&log, msg);
            busy.store(false, Ordering::Relaxed);
        });
    }

    // ------------------------------------------------------------------
    // Input bridge: egui events -> VNC pointer/keys + ADB keymap actions
    // ------------------------------------------------------------------

    pub fn handle_input(&mut self, ctx: &egui::Context) {
        if !self.vm_running() {
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        let cfg = self.settings.active().clone();
        let rect = self.screen_rect;
        // Owned clones so we never hold a borrow of self across mutable calls.
        let Some(input_tx) = self.vnc.as_ref().map(|h| h.input.clone()) else {
            return;
        };
        let (gw, gh) = {
            let Some(vnc) = self.vnc.as_ref() else { return };
            let f = vnc.frame.lock().unwrap();
            (f.w.max(1) as f32, f.h.max(1) as f32)
        };

        for ev in events {
            match ev {
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => {
                    if !rect.contains(pos) {
                        continue;
                    }
                    let rel = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    let rel_y = ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
                    let gx = (rel * gw) as u16;
                    let gy = (rel_y * gh) as u16;
                    match button {
                        egui::PointerButton::Primary => {
                            let mask = if pressed { 1u8 } else { 0u8 };
                            self.pointer_mask = mask;
                            let _ = input_tx.send(ToVnc::Pointer { mask, x: gx, y: gy });
                        }
                        egui::PointerButton::Secondary => {
                            // Right button = camera look through the keymap.
                            if pressed {
                                self.look_active = true;
                                self.look_last = Some(pos);
                                self.look_accum = (0, 0);
                            } else if self.look_active {
                                self.flush_look(&cfg);
                                self.look_active = false;
                                self.look_last = None;
                            }
                        }
                        _ => {}
                    }
                }
                egui::Event::PointerMoved(pos) => {
                    if self.pointer_mask != 0 && rect.contains(pos) {
                        let rel = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                        let rel_y = ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
                        let gx = (rel * gw) as u16;
                        let gy = (rel_y * gh) as u16;
                        let _ = input_tx.send(ToVnc::Pointer {
                            mask: self.pointer_mask,
                            x: gx,
                            y: gy,
                        });
                    }
                    if self.look_active && rect.contains(pos) {
                        if let Some(last) = self.look_last {
                            let dx = (pos.x - last.x) as i32;
                            let dy = (pos.y - last.y) as i32;
                            self.look_accum.0 += dx;
                            self.look_accum.1 += dy;
                            // Flush in chunks so camera-look stays responsive.
                            if self.look_accum.0.abs() + self.look_accum.1.abs() >= 24 {
                                self.flush_look(&cfg);
                            }
                        }
                        self.look_last = Some(pos);
                    }
                }
                egui::Event::Key {
                    key,
                    pressed,
                    modifiers,
                    ..
                } => {
                    self.handle_key(&cfg, key, pressed, &modifiers);
                }
                _ => {}
            }
        }
    }

    /// Send accumulated right-drag delta as a relative (camera) swipe.
    pub fn flush_look(&mut self, cfg: &engine2_core::InstanceConfig) {
        let (dx, dy) = self.look_accum;
        if dx == 0 && dy == 0 {
            return;
        }
        self.look_accum = (0, 0);
        let Some(profile) = self.profiles.get(self.profile_sel).cloned() else {
            return;
        };
        let adb = AdbClient::for_instance(cfg);
        std::thread::spawn(move || {
            for m in profile.resolve("Mouse2") {
                for cmd in action_to_adb(&m.action, dx, dy) {
                    let _ = adb.shell(&cmd);
                }
            }
        });
    }

    pub fn handle_key(
        &mut self,
        cfg: &engine2_core::InstanceConfig,
        key: egui::Key,
        pressed: bool,
        modifiers: &egui::Modifiers,
    ) {
        // Global shortcuts (Ctrl+Alt+...).
        if modifiers.ctrl && modifiers.alt {
            if pressed {
                match key {
                    egui::Key::S => self.screenshot(),
                    egui::Key::V => self.adb_task(|adb| {
                        adb.vibrate(300)
                            .map(|_| "vibration sent".into())
                            .unwrap_or_else(|e| format!("vibrate: {e}"))
                    }),
                    egui::Key::ArrowUp => self.adb_task(|adb| {
                        adb.set_volume_percent(100)
                            .map(|_| "volume up".into())
                            .unwrap_or_else(|e| format!("volume: {e}"))
                    }),
                    egui::Key::ArrowDown => self.adb_task(|adb| {
                        adb.set_volume_percent(0)
                            .map(|_| "volume down".into())
                            .unwrap_or_else(|e| format!("volume: {e}"))
                    }),
                    _ => {}
                }
            }
            return;
        }

        let Some(trigger) = key_trigger(key) else {
            return;
        };

        let profile = self.profiles.get(self.profile_sel).cloned();
        if self.keymap_enabled {
            if let Some(p) = profile {
                let hits = p.resolve(trigger);
                if !hits.is_empty() {
                    if pressed {
                        let already = self.holds.contains_key(trigger);
                        if !already {
                            let adb = AdbClient::for_instance(cfg);
                            // Repeating thread for movement (hold-to-run).
                            let any_hold = hits
                                .iter()
                                .any(|m| matches!(m.action, engine2_keymap::Action::Swipe { .. }));
                            if any_hold {
                                let stop = Arc::new(AtomicBool::new(false));
                                self.holds.insert(trigger.to_string(), stop.clone());
                                std::thread::spawn(move || {
                                    while !stop.load(Ordering::Relaxed) {
                                        for m in &hits {
                                            for cmd in action_to_adb(&m.action, 0, 0) {
                                                let _ = adb.shell(&cmd);
                                            }
                                        }
                                        std::thread::sleep(std::time::Duration::from_millis(130));
                                    }
                                });
                            } else {
                                std::thread::spawn(move || {
                                    for m in &hits {
                                        for cmd in action_to_adb(&m.action, 0, 0) {
                                            let _ = adb.shell(&cmd);
                                        }
                                    }
                                });
                            }
                        }
                    } else if let Some(stop) = self.holds.remove(trigger) {
                        stop.store(true, Ordering::Relaxed);
                    }
                    return; // consumed by keymap; do not forward to guest keyboard
                }
            }
        }

        // Not mapped: forward to guest keyboard via VNC.
        if let Some(keysym) = keysym_for(key) {
            if let Some(vnc) = self.vnc.as_ref() {
                let _ = vnc.input.send(ToVnc::Key {
                    down: pressed,
                    keysym,
                });
            }
        }
    }

    pub fn screenshot(&mut self) {
        let Some(qemu) = self.qemu_found.clone() else {
            return;
        };
        let cfg = self.settings.active().clone();
        let dirs = instance::instance_dirs(&self.settings.data_root, &cfg.name);
        let _ = std::fs::create_dir_all(&dirs.screenshots);
        self.adb_task(move |adb| match adb.screenshot_png() {
            Ok(png) => {
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let path = dirs.screenshots.join(format!("shot-{ts}.png"));
                match std::fs::write(&path, &png) {
                    Ok(()) => format!("Screenshot saved: {}", path.display()),
                    Err(e) => format!("Screenshot write failed: {e}"),
                }
            }
            Err(e) => format!("Screenshot failed: {e}"),
        });
        let _ = qemu;
    }

    /// Apply performance tunes + game trim in one shot.
    pub fn optimize_guest(&mut self) {
        self.adb_task(|adb| {
            let mut report = Vec::new();
            if let Ok(lines) = engine2_bridge::perf::apply_tunes(adb) {
                report.extend(lines);
            }
            if let Ok(pairs) = engine2_image::apply_game_trim(adb) {
                for (pkg, out) in pairs {
                    report.push(format!("trim {pkg} -> {out}"));
                }
            }
            format!("Optimization applied:\n  {}", report.join("\n  "))
        });
    }

    /// Re-detect qemu / acceleration (after settings change).
    pub fn refresh_env(&mut self) {
        self.qemu_found = qemu::find_qemu(self.settings.qemu_path.as_deref());
        self.accel = self
            .qemu_found
            .as_deref()
            .and_then(|q| AccelInfo::detect(q).ok());
        self.gpu = engine2_bridge::gpu::describe_gpu();
        self.audio_backend = self
            .qemu_found
            .as_deref()
            .and_then(engine2_bridge::audio::probe_backend);
    }

    /// Copy a dirty VNC frame into the egui texture.
    pub fn update_texture(&mut self, ctx: &egui::Context) {
        let Some(vnc) = &self.vnc else { return };
        let frame = vnc.frame.clone();
        let f = frame.lock().unwrap();
        if !f.is_dirty() || f.w == 0 || f.h == 0 {
            return;
        }
        if f.rgba.len() != f.w as usize * f.h as usize * 4 {
            return;
        }
        let size = [f.w as usize, f.h as usize];
        let img = egui::ColorImage::from_rgba_unmultiplied(size, &f.rgba);
        f.clear_dirty();
        drop(f);
        if self.texture.is_none() {
            self.texture =
                Some(ctx.load_texture("guest-screen", img, egui::TextureOptions::LINEAR));
        } else if let Some(t) = self.texture.as_mut() {
            t.set(img, egui::TextureOptions::LINEAR);
        }
    }
}

/// egui::Key -> keymap trigger name.
pub fn key_trigger(key: egui::Key) -> Option<&'static str> {
    use egui::Key::*;
    Some(match key {
        A => "KeyA",
        B => "KeyB",
        C => "KeyC",
        D => "KeyD",
        E => "KeyE",
        F => "KeyF",
        G => "KeyG",
        H => "KeyH",
        I => "KeyI",
        J => "KeyJ",
        K => "KeyK",
        L => "KeyL",
        M => "KeyM",
        N => "KeyN",
        O => "KeyO",
        P => "KeyP",
        Q => "KeyQ",
        R => "KeyR",
        S => "KeyS",
        T => "KeyT",
        U => "KeyU",
        V => "KeyV",
        W => "KeyW",
        X => "KeyX",
        Y => "KeyY",
        Z => "KeyZ",
        Space => "Space",
        Enter => "Enter",
        Escape => "Escape",
        Tab => "Tab",
        ArrowLeft => "Left",
        ArrowRight => "Right",
        ArrowUp => "Up",
        ArrowDown => "Down",
        _ => return None,
    })
}

fn keysym_for(key: egui::Key) -> Option<u32> {
    engine2_bridge::vnc::named_keysym(key_trigger(key)?)
}
