//! Engine02 UI rendering: top bar, sidebar, tabs, status bar.

use crate::app::{Engine2App, ImgMsg, Tab, TABS};
use eframe::egui;
use engine2_core::GpuMode;
use engine2_image as imgman;
use std::sync::atomic::Ordering;

impl eframe::App for Engine2App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_logs();
        self.drain_img_msgs();
        self.update_texture(ctx);

        self.draw_top(ctx);
        self.draw_side(ctx);
        self.draw_right_side(ctx);
        self.draw_status(ctx);

        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            Tab::Screen => self.ui_screen(ui),
            Tab::Apps => self.ui_apps(ui),
            Tab::Keymap => self.ui_keymap(ui),
            Tab::Images => self.ui_images(ui),
            Tab::Settings => self.ui_settings(ui),
            Tab::Logs => self.ui_logs(ui),
        });

        self.handle_input(ctx);

        let repaint = if self.vm_running() {
            std::time::Duration::from_millis(50)
        } else {
            std::time::Duration::from_millis(500)
        };
        ctx.request_repaint_after(repaint);
    }
}

impl Engine2App {
    fn drain_logs(&mut self) {
        let mut fresh = 0;
        while let Ok(msg) = self.log_rx.try_recv() {
            self.logs.push(msg);
            fresh += 1;
            if self.logs.len() > 800 {
                self.logs.drain(0..200);
            }
            if fresh > 200 {
                break;
            }
        }
    }

    fn drain_img_msgs(&mut self) {
        while let Ok(msg) = self.img_rx.try_recv() {
            match msg {
                ImgMsg::IsoReady(path) => {
                    let inst = self.settings.active_mut();
                    inst.installer_iso = Some(path.display().to_string());
                    inst.installed = false;
                    let shown = path.display().to_string();
                    if let Err(e) = self.settings.save() {
                        self.log(format!("settings save failed: {e}"));
                    }
                    self.log(format!(
                        "Installer ISO ready: {shown} - press Start for the guided install"
                    ));
                }
                ImgMsg::ToolsDone(Ok(adb)) => {
                    self.settings.adb_path = Some(adb.clone());
                    if let Err(e) = self.settings.save() {
                        self.log(format!("settings save failed: {e}"));
                    }
                    self.log(format!("platform-tools installed: {}", adb.display()));
                }
                ImgMsg::ToolsDone(Err(e)) => {
                    self.log(format!("platform-tools install failed: {e}"));
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Chrome
    // ------------------------------------------------------------------

    fn draw_top(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_panel").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("Engine02");
                ui.separator();

                let names: Vec<String> = self
                    .settings
                    .instances
                    .iter()
                    .map(|i| i.name.clone())
                    .collect();
                let active = self
                    .settings
                    .active_instance
                    .min(names.len().saturating_sub(1));
                egui::ComboBox::from_label("Instance")
                    .selected_text(names.get(active).cloned().unwrap_or_default())
                    .show_ui(ui, |ui| {
                        for (i, n) in names.iter().enumerate() {
                            ui.selectable_value(&mut self.settings.active_instance, i, n.clone());
                        }
                    });
                if ui.small_button("+ New").clicked() {
                    let name = self.settings.add_instance();
                    let _ = self.settings.save();
                    self.log(format!("Instance {name} created"));
                }

                ui.separator();
                let (text, color) = if !self.vm_running() {
                    ("Stopped", egui::Color32::GRAY)
                } else if self.boot_done.load(Ordering::Relaxed) {
                    ("Running (booted)", egui::Color32::from_rgb(80, 220, 100))
                } else {
                    ("Booting...", egui::Color32::from_rgb(240, 200, 60))
                };
                ui.label(egui::RichText::new(format!("● {text}")).color(color));

                if !self.vm_running() {
                    if ui.button("Start").clicked() {
                        self.start_vm();
                    }
                } else {
                    if ui
                        .button(
                            egui::RichText::new("Stop")
                                .color(egui::Color32::from_rgb(255, 120, 120)),
                        )
                        .clicked()
                    {
                        self.stop_vm();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Spinner::new().size(14.0));
                    });
                }

                ui.separator();
                let cfg = self.settings.active().clone();
                ui.monospace(format!("adb {}", cfg.adb_serial()));
                ui.monospace(format!("vnc :{}", cfg.vnc_port()));
            });
            ui.add_space(2.0);
        });
    }

    fn draw_side(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("side_panel")
            .default_width(150.0)
            .show(ctx, |ui| {
                ui.add_space(8.0);
                ui.vertical_centered_justified(|ui| {
                    for (tab, name) in TABS {
                        let selected = self.tab == tab;
                        if ui
                            .selectable_label(selected, format!("  {name}  "))
                            .clicked()
                        {
                            self.tab = tab;
                        }
                        ui.add_space(2.0);
                    }
                });
                if self.vm_running() {
                    ui.separator();
                    ui.vertical_centered(|ui| {
                        ui.small("guest screen");
                        let cfg = self.settings.active();
                        ui.small(format!("{}x{}", cfg.width, cfg.height));
                        ui.small(format!("{} MB / {} cores", cfg.ram_mb, cfg.cpu_cores));
                    });
                }
            });
    }

    // ------------------------------------------------------------------
    // Right-side quick control panel (LDPlayer-style vertical toolbar)
    // ------------------------------------------------------------------

    fn draw_right_side(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("control_panel")
            .resizable(false)
            .default_width(72.0)
            .show(ctx, |ui| {
                ui.add_space(6.0);
                ui.vertical_centered_justified(|ui| {
                    ui.small("controls");
                    ui.add_space(4.0);

                    // --- Android navigation ---
                    if side_btn(ui, "Bk", "Back (Android nav)").clicked() {
                        self.adb_task(|adb| {
                            adb.shell("input keyevent 4")
                                .map(|_| "Back".into())
                                .unwrap_or_else(|e| format!("back: {e}"))
                        });
                    }
                    if side_btn(ui, "Ho", "Home (Android nav)").clicked() {
                        self.adb_task(|adb| {
                            adb.shell("input keyevent 3")
                                .map(|_| "Home".into())
                                .unwrap_or_else(|e| format!("home: {e}"))
                        });
                    }
                    if side_btn(ui, "Re", "Recents (Android nav)").clicked() {
                        self.adb_task(|adb| {
                            adb.shell("input keyevent 187")
                                .map(|_| "Recents".into())
                                .unwrap_or_else(|e| format!("recents: {e}"))
                        });
                    }
                    ui.separator();

                    // --- Volume ---
                    let cur = self.settings.active().audio_volume as i16;
                    if side_btn(ui, "V+", "Volume up (+10)").clicked() {
                        let v = (cur + 10).clamp(0, 100) as u8;
                        self.settings.active_mut().audio_volume = v;
                        let _ = self.settings.save();
                        self.adb_task(move |adb| {
                            adb.set_volume_percent(v)
                                .map(|_| format!("volume {v}%"))
                                .unwrap_or_else(|e| format!("volume: {e}"))
                        });
                    }
                    if side_btn(ui, "V-", "Volume down (-10)").clicked() {
                        let v = (cur - 10).clamp(0, 100) as u8;
                        self.settings.active_mut().audio_volume = v;
                        let _ = self.settings.save();
                        self.adb_task(move |adb| {
                            adb.set_volume_percent(v)
                                .map(|_| format!("volume {v}%"))
                                .unwrap_or_else(|e| format!("volume: {e}"))
                        });
                    }
                    ui.separator();

                    // --- Capture / haptics / APK ---
                    if side_btn(ui, "Cam", "Screenshot (Ctrl+Alt+S)").clicked() {
                        self.screenshot();
                    }
                    if side_btn(ui, "Vib", "Vibrate").clicked() {
                        self.adb_task(|adb| {
                            adb.vibrate(300)
                                .map(|_| "vibration sent".into())
                                .unwrap_or_else(|e| format!("vibrate: {e}"))
                        });
                    }
                    if side_btn(ui, "APK", "Install the .apk path set in the Apps tab").clicked() {
                        let path = self.install_path.trim().to_string();
                        if path.is_empty() {
                            self.log("Set an .apk path in the Apps tab first");
                        } else {
                            self.adb_task(move |adb| {
                                adb.install_apk(std::path::Path::new(&path))
                                    .map(|out| format!("Install OK: {out}"))
                                    .unwrap_or_else(|e| format!("Install failed: {e}"))
                            });
                        }
                    }
                    ui.separator();

                    // --- Modes ---
                    if ui
                        .selectable_label(self.keymap_enabled, "Map")
                        .on_hover_text("Keyboard mapping on/off")
                        .clicked()
                    {
                        self.keymap_enabled = !self.keymap_enabled;
                    }
                    if side_btn(ui, "Opt", "Apply performance tunes + game trim").clicked() {
                        self.optimize_guest();
                    }
                    if side_btn(ui, "FS", "Toggle fullscreen").clicked() {
                        self.fullscreen = !self.fullscreen;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                    }
                });
            });
    }

    fn draw_status(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.small(monospace_qemu(self.qemu_found.as_deref()));
                ui.separator();
                ui.small(match &self.accel {
                    Some(a) => {
                        format!(
                            "accel: {}{}",
                            a.chosen,
                            if a.accelerated {
                                " (hw)"
                            } else {
                                " (software!)"
                            }
                        )
                    }
                    None => "accel: unknown (qemu missing?)".to_string(),
                });
                ui.separator();
                ui.small(format!("GPU: {}", self.gpu));
                ui.separator();
                ui.small(format!("data: {}", self.settings.data_root.display()));
            });
        });
    }

    // ------------------------------------------------------------------
    // Screen tab
    // ------------------------------------------------------------------

    fn ui_screen(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Screenshot").clicked() {
                self.screenshot();
            }
            let mut vol = self.settings.active().audio_volume;
            let resp = ui.add(egui::Slider::new(&mut vol, 0u8..=100).text("volume"));
            self.settings.active_mut().audio_volume = vol;
            if resp.drag_stopped() {
                let v = vol;
                self.adb_task(move |adb| {
                    adb.set_volume_percent(v)
                        .map(|_| format!("volume set to {v}%"))
                        .unwrap_or_else(|e| format!("volume failed: {e}"))
                });
            }
            if ui.button("Vibrate").clicked() {
                self.adb_task(|adb| {
                    adb.vibrate(300)
                        .map(|_| "vibration pulse sent".into())
                        .unwrap_or_else(|e| format!("vibrate: {e}"))
                });
            }
            if ui.button("Optimize (tune + trim)").clicked() {
                self.optimize_guest();
            }
            ui.separator();
            ui.checkbox(&mut self.keymap_enabled, "keymap");
            let names: Vec<String> = self.profiles.iter().map(|p| p.name.clone()).collect();
            let sel = self.profile_sel.min(names.len().saturating_sub(1));
            egui::ComboBox::from_label("Profile")
                .selected_text(names.get(sel).cloned().unwrap_or_default())
                .show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut self.profile_sel, i, n.clone());
                    }
                });
        });
        ui.separator();

        let (gw, gh) = {
            let cfg = self.settings.active();
            match &self.vnc {
                Some(v) => {
                    let f = v.frame.lock().unwrap();
                    if f.w > 0 && f.h > 0 {
                        (f.w as f32, f.h as f32)
                    } else {
                        (cfg.width as f32, cfg.height as f32)
                    }
                }
                None => (cfg.width as f32, cfg.height as f32),
            }
        };

        let avail = ui.available_size();
        let scale = if gw > 0.0 && gh > 0.0 {
            (avail.x / gw).min(avail.y / gh).min(2.0)
        } else {
            1.0
        };
        let size = egui::vec2(gw * scale, gh * scale);
        let (rect, _resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        self.screen_rect = rect;

        if let Some(tex) = &self.texture {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(tex.id(), rect, uv, egui::Color32::WHITE);
        } else {
            ui.painter()
                .rect_filled(rect, 4.0, egui::Color32::from_rgb(18, 18, 24));
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                if self.vm_running() {
                    "Waiting for guest screen..."
                } else if self.bundle.as_ref().and_then(|b| b.system_image.clone()).is_some() {
                    "Press Start to boot the guest.\nThe bundled preinstalled Android image boots directly:\nper-instance data lives in a copy-on-write overlay."
                } else {
                    "Press Start to boot the guest.\nFirst boot runs the guided Android installer\n(pick an ISO in the Images tab)."
                },
                egui::TextStyle::Heading.resolve(ui.style()),
                egui::Color32::from_rgb(150, 150, 160),
            );
        }

        if self.vm_running() && !self.boot_done.load(Ordering::Relaxed) {
            ui.painter().text(
                egui::pos2(rect.center().x, rect.bottom() - 14.0),
                egui::Align2::CENTER_CENTER,
                if self.bundle.as_ref().and_then(|b| b.system_image.clone()).is_some() {
                    "Booting the bundled preinstalled Android image - first boot can take several minutes on software rendering"
                } else {
                    "Booting - complete the guided installer inside this screen on first boot"
                },
                egui::TextStyle::Small.resolve(ui.style()),
                egui::Color32::from_rgb(240, 200, 60),
            );
        }
    }

    // ------------------------------------------------------------------
    // Apps tab
    // ------------------------------------------------------------------

    fn ui_apps(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.install_path)
                    .desired_width(ui.available_width() - 260.0)
                    .hint_text("Path to .apk file"),
            );
            if ui.button("Install APK").clicked() {
                let path = self.install_path.trim().to_string();
                if path.is_empty() {
                    self.log("Give the path to an .apk file first");
                } else {
                    self.adb_task(move |adb| {
                        let p = std::path::PathBuf::from(&path);
                        adb.install_apk(&p)
                            .map(|out| format!("Install OK: {out}"))
                            .unwrap_or_else(|e| format!("Install failed: {e}"))
                    });
                }
            }
            if ui.button("Refresh packages").clicked() {
                let pkgs = self.packages.clone();
                self.adb_task(move |adb| {
                    let list = adb
                        .list_packages()
                        .unwrap_or_else(|e| vec![format!("error: {e}")]);
                    *pkgs.lock().unwrap() = Some(list);
                    "Package list refreshed".into()
                });
            }
        });
        ui.separator();

        let snapshot = self.packages.lock().unwrap().clone();
        egui::ScrollArea::vertical().show(ui, |ui| match snapshot {
            None => {
                ui.label("Press Refresh packages to list user-installed apps.");
            }
            Some(list) => {
                for pkg in &list {
                    ui.horizontal(|ui| {
                        ui.monospace(pkg);
                        if ui.small_button("Uninstall").clicked() {
                            let p = pkg.clone();
                            let store = self.packages.clone();
                            self.adb_task(move |adb| {
                                let out = adb.uninstall(&p).unwrap_or_else(|e| e.to_string());
                                let _ = adb.list_packages().map(|l| {
                                    *store.lock().unwrap() = Some(l);
                                });
                                format!("uninstall {p}: {out}")
                            });
                        }
                    });
                }
            }
        });
    }

    // ------------------------------------------------------------------
    // Keymap tab
    // ------------------------------------------------------------------

    fn ui_keymap(&mut self, ui: &mut egui::Ui) {
        let sel = self.profile_sel.min(self.profiles.len().saturating_sub(1));
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(format!("Profile: {}", self.profiles[sel].name)).strong());
            if ui.button("Save profile").clicked() {
                let dir = engine2_core::paths::profiles_dir(&self.settings.data_root);
                match engine2_keymap::save_profile(&self.profiles[sel].clone(), &dir) {
                    Ok(()) => self.log(format!("Profile saved to {}", dir.display())),
                    Err(e) => self.log(format!("Save failed: {e}")),
                }
            }
        });
        ui.label(
            "Triggers: KeyW, Space, Enter, Left... Mouse0 = left button (natural touch), Mouse2 = right button (camera look).",
        );
        ui.separator();

        egui::ScrollArea::vertical().show(ui, |ui| {
            let mut to_delete: Option<String> = None;
            egui::Grid::new("mapping_grid")
                .striped(true)
                .min_col_width(60.0)
                .show(ui, |ui| {
                    ui.strong("trigger");
                    ui.strong("action");
                    ui.strong("parameters");
                    ui.strong("");
                    ui.end_row();

                    let n = self.profiles[sel].mappings.len();
                    for idx in 0..n {
                        let m = &mut self.profiles[sel].mappings[idx];
                        ui.add(egui::TextEdit::singleline(&mut m.trigger).desired_width(70.0));
                        match &mut m.action {
                            engine2_keymap::Action::Tap { x, y } => {
                                ui.label("tap");
                                ui.horizontal(|ui| {
                                    ui.add(egui::DragValue::new(x).prefix("x "));
                                    ui.add(egui::DragValue::new(y).prefix("y "));
                                });
                            }
                            engine2_keymap::Action::Swipe {
                                x1,
                                y1,
                                x2,
                                y2,
                                dur_ms,
                                relative,
                            } => {
                                ui.label(if *relative {
                                    "look (relative swipe)"
                                } else {
                                    "swipe"
                                });
                                ui.horizontal(|ui| {
                                    ui.add(egui::DragValue::new(x1).prefix("x1 "));
                                    ui.add(egui::DragValue::new(y1).prefix("y1 "));
                                    if !*relative {
                                        ui.add(egui::DragValue::new(x2).prefix("x2 "));
                                        ui.add(egui::DragValue::new(y2).prefix("y2 "));
                                    }
                                    ui.add(egui::DragValue::new(dur_ms).suffix("ms"));
                                    ui.checkbox(relative, "relative");
                                });
                            }
                            engine2_keymap::Action::Key { keycode } => {
                                ui.label("keyevent");
                                ui.horizontal(|ui| {
                                    ui.add(egui::DragValue::new(keycode));
                                });
                            }
                        }
                        ui.horizontal(|ui| {
                            ui.small(&m.note);
                            let id = m.id.clone();
                            if ui.small_button("del").clicked() {
                                to_delete = Some(id);
                            }
                        });
                        ui.end_row();
                    }
                });
            if let Some(id) = to_delete {
                self.profiles[sel].mappings.retain(|m| m.id != id);
            }
        });

        ui.separator();
        ui.heading("Add mapping");
        egui::Grid::new("add_grid").show(ui, |ui| {
            ui.label("trigger");
            ui.add(egui::TextEdit::singleline(&mut self.draft_trigger).desired_width(90.0));
            ui.end_row();

            ui.label("kind");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.draft_kind, 0, "tap");
                ui.selectable_value(&mut self.draft_kind, 1, "swipe");
                ui.selectable_value(&mut self.draft_kind, 2, "keyevent");
            });
            ui.end_row();

            ui.label("parameters");
            ui.horizontal(|ui| match self.draft_kind {
                0 => {
                    ui.add(egui::DragValue::new(&mut self.draft_xy[0]).prefix("x "));
                    ui.add(egui::DragValue::new(&mut self.draft_xy[1]).prefix("y "));
                }
                1 => {
                    ui.add(egui::DragValue::new(&mut self.draft_xy[0]).prefix("x1 "));
                    ui.add(egui::DragValue::new(&mut self.draft_xy[1]).prefix("y1 "));
                    ui.add(egui::DragValue::new(&mut self.draft_xy[2]).prefix("x2 "));
                    ui.add(egui::DragValue::new(&mut self.draft_xy[3]).prefix("y2 "));
                    ui.add(egui::DragValue::new(&mut self.draft_dur).suffix("ms"));
                }
                _ => {
                    ui.add(egui::DragValue::new(&mut self.draft_keycode).prefix("code "));
                }
            });
            ui.end_row();
        });
        if ui.button("Add").clicked() {
            let trigger = self.draft_trigger.trim().to_string();
            if trigger.is_empty() {
                self.log("Trigger needed, e.g. KeyW");
            } else {
                let action = match self.draft_kind {
                    0 => engine2_keymap::Action::Tap {
                        x: self.draft_xy[0],
                        y: self.draft_xy[1],
                    },
                    1 => engine2_keymap::Action::Swipe {
                        x1: self.draft_xy[0],
                        y1: self.draft_xy[1],
                        x2: self.draft_xy[2],
                        y2: self.draft_xy[3],
                        dur_ms: self.draft_dur,
                        relative: false,
                    },
                    _ => engine2_keymap::Action::Key {
                        keycode: self.draft_keycode,
                    },
                };
                let id = format!("u{}-{}", trigger, self.profiles[sel].mappings.len());
                self.profiles[sel].mappings.push(engine2_keymap::Mapping {
                    id,
                    trigger,
                    action,
                    note: "user mapping".into(),
                });
            }
        }
    }

    // ------------------------------------------------------------------
    // Images tab
    // ------------------------------------------------------------------

    fn ui_images(&mut self, ui: &mut egui::Ui) {
        ui.heading("System images (prebuilt - no AOSP compilation)");
        ui.label(
            "Download an installer ISO, then press Start: the guided Android installer runs inside the guest screen.",
        );
        ui.separator();

        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.expected_sha)
                    .desired_width(560.0)
                    .hint_text(
                        "Expected SHA-256 (optional, verification runs automatically when given)",
                    ),
            );
        });

        let sha = self.expected_sha.trim().to_string();
        let sources = imgman::builtin_sources();
        let cache = engine2_core::paths::cache_dir(&self.settings.data_root);
        for src in sources {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(src.name).strong());
                ui.small(format!(
                    "Android {}{}",
                    src.android,
                    if src.low_end_friendly {
                        " - low-end friendly"
                    } else {
                        ""
                    }
                ));
                let dest = cache.join(format!("{}.iso", src.id));
                let already = dest.exists();
                if already {
                    ui.label(
                        egui::RichText::new("downloaded")
                            .color(egui::Color32::from_rgb(80, 220, 100)),
                    );
                }
                let dl = ui.add_enabled(
                    !already && !self.download_busy(),
                    egui::Button::new("Download"),
                );
                if dl.clicked() {
                    let url = src.url.to_string();
                    let dest = dest.clone();
                    let prog = self.download.clone();
                    let log = self.log_tx.clone();
                    let itx = self.img_tx.clone();
                    let sha = sha.clone();
                    std::thread::spawn(move || {
                        let dl = imgman::Downloader::new();
                        let result = dl.download(
                            &url,
                            &dest,
                            if sha.is_empty() { None } else { Some(&sha) },
                            |done, total| {
                                *prog.lock().unwrap() =
                                    Some((dest.display().to_string(), done, total));
                            },
                        );
                        *prog.lock().unwrap() = None;
                        match result {
                            Ok(hash) => {
                                let _ = log
                                    .send(format!("Downloaded {} (sha256 {hash})", dest.display()));
                                let _ = itx.send(ImgMsg::IsoReady(dest));
                            }
                            Err(e) => {
                                let _ = log.send(format!("Download failed: {e}"));
                            }
                        }
                    });
                }
                ui.small(src.url);
            });
        }
        ui.separator();

        ui.heading("Android platform-tools (adb)");
        ui.horizontal(|ui| {
            let tools_dir = engine2_core::paths::platform_tools_dir(&self.settings.data_root);
            let have = tools_dir
                .join(if cfg!(windows) { "adb.exe" } else { "adb" })
                .exists();
            if have {
                ui.label(
                    egui::RichText::new("installed").color(egui::Color32::from_rgb(80, 220, 100)),
                );
            }
            if ui
                .add_enabled(
                    !have && !self.download_busy(),
                    egui::Button::new("Download adb"),
                )
                .clicked()
            {
                let url = imgman::platform_tools_url().to_string();
                let cache = cache.clone();
                let tools_dir = tools_dir.clone();
                let prog = self.download.clone();
                let log = self.log_tx.clone();
                let itx = self.img_tx.clone();
                let sha = sha.clone();
                std::thread::spawn(move || {
                    let dl = imgman::Downloader::new();
                    let zip_path = cache.join("platform-tools.zip");
                    let r = dl
                        .download(
                            &url,
                            &zip_path,
                            if sha.is_empty() { None } else { Some(&sha) },
                            |done, total| {
                                *prog.lock().unwrap() =
                                    Some((zip_path.display().to_string(), done, total));
                            },
                        )
                        .and_then(|_| {
                            imgman::extract_zip(
                                &zip_path,
                                &tools_dir.parent().unwrap_or(&tools_dir),
                            )?;
                            let adb = tools_dir.join(if cfg!(windows) { "adb.exe" } else { "adb" });
                            if adb.exists() {
                                Ok(adb)
                            } else {
                                Err(anyhow::anyhow!(
                                    "adb not found after extraction at {}",
                                    adb.display()
                                ))
                            }
                        });
                    *prog.lock().unwrap() = None;
                    let _ = itx.send(ImgMsg::ToolsDone(r.map_err(|e| e.to_string())));
                    let _ = log;
                });
            }
            ui.small(imgman::platform_tools_url());
        });

        if let Some((label, done, total)) = self.download.lock().unwrap().clone() {
            ui.add_space(6.0);
            if total > 0 {
                let frac = done as f32 / total as f32;
                ui.add(egui::ProgressBar::new(frac).text(format!(
                    "{label}: {:.1} / {:.1} MiB",
                    done as f32 / 1e6,
                    total as f32 / 1e6
                )));
            } else {
                ui.add(egui::ProgressBar::new(0.5).text(format!("{label}: {} bytes", done)));
            }
        }

        ui.separator();
        ui.heading("Guest disk");
        let cfg = self.settings.active().clone();
        let dirs = engine2_core::instance::instance_dirs(&self.settings.data_root, &cfg.name);
        ui.label(format!("Disk: {}", dirs.disk.display()));
        ui.horizontal(|ui| {
            if dirs.disk.exists() {
                ui.label(
                    egui::RichText::new("exists").color(egui::Color32::from_rgb(80, 220, 100)),
                );
            } else if ui.button("Create disk now").clicked() {
                if let Some(qemu) = self.qemu_found.clone() {
                    if let Some(qi) = imgman::find_qemu_img(&qemu) {
                        match imgman::create_disk(&qi, &dirs.disk, cfg.disk_gib) {
                            Ok(()) => self.log("Disk created"),
                            Err(e) => self.log(format!("qemu-img failed: {e}")),
                        }
                    } else {
                        self.log("qemu-img not found (install QEMU or set the path)");
                    }
                } else {
                    self.log("QEMU not found");
                }
            }
            ui.small(format!("{} GiB (sparse, grows as used)", cfg.disk_gib));
        });
    }

    fn download_busy(&self) -> bool {
        self.download.lock().unwrap().is_some()
    }

    // ------------------------------------------------------------------
    // Settings tab
    // ------------------------------------------------------------------

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            let mut cfg_changed = false;
            ui.heading("Instance (performance)");
            let host_cores = engine2_core::hw::cpu_count().min(8);
            egui::Grid::new("perf_grid").num_columns(2).show(ui, |ui| {
                ui.label("Name");
                let name_changed = {
                    let name = &mut self.settings.active_mut().name;
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(180.0));
                    r.changed()
                };
                cfg_changed |= name_changed;
                ui.end_row();

                ui.label("Guest RAM (MB)");
                ui.horizontal(|ui| {
                    let ram = &mut self.settings.active_mut().ram_mb;
                    ui.add(egui::Slider::new(ram, 1024..=4096).step_by(128.0));
                    ui.small("2-3 GB targets low-end hosts");
                });
                ui.end_row();

                ui.label("CPU cores");
                let mut cores = self.settings.active().cpu_cores;
                ui.add(egui::Slider::new(&mut cores, 1..=host_cores));
                self.settings.active_mut().cpu_cores = cores;
                ui.end_row();

                ui.label("Resolution");
                let cfg = self.settings.active().clone();
                egui::ComboBox::from_id_source("res_combo")
                    .selected_text(format!("{}x{}", cfg.width, cfg.height))
                    .show_ui(ui, |ui| {
                        let presets = [(1280u32, 720u32), (960, 540), (1600, 900), (1920, 1080)];
                        let cur = (cfg.width, cfg.height);
                        for (w, h) in presets {
                            if ui
                                .selectable_label((w, h) != cur, format!("{w}x{h}"))
                                .clicked()
                            {
                                let c = self.settings.active_mut();
                                c.width = w;
                                c.height = h;
                            }
                        }
                    });
                ui.end_row();

                ui.label("Graphics mode");
                let mut mode = self.settings.active().gpu_mode;
                egui::ComboBox::from_id_source("gpu_combo")
                    .selected_text(gpu_mode_label(mode))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut mode, GpuMode::Auto, "Auto (recommended)");
                        ui.selectable_value(&mut mode, GpuMode::Virgl, "Virgl (host GL, Linux)");
                        ui.selectable_value(&mut mode, GpuMode::Virtio2D, "virtio-gpu 2D");
                        ui.selectable_value(&mut mode, GpuMode::Software, "Software (slowest)");
                    });
                self.settings.active_mut().gpu_mode = mode;
                ui.end_row();

                ui.label("Disk size (GiB)");
                let mut disk = self.settings.active().disk_gib;
                ui.add(egui::DragValue::new(&mut disk).clamp_range(4..=64));
                self.settings.active_mut().disk_gib = disk;
                ui.end_row();

                ui.label("ADB port");
                let mut port = self.settings.active().adb_port;
                ui.add(egui::DragValue::new(&mut port).clamp_range(1024..=65000));
                self.settings.active_mut().adb_port = port;
                ui.end_row();
            });

            ui.separator();
            ui.heading("Network");
            egui::Grid::new("net_grid").num_columns(2).show(ui, |ui| {
                ui.label("Port forwards");
                ui.vertical(|ui| {
                    let fwds = self.settings.active().port_forwards.clone();
                    for (i, (host, proto, guest)) in fwds.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.monospace(format!("{proto:?} {host} -> {guest}"));
                            if ui.small_button("remove").clicked() {
                                self.settings.active_mut().port_forwards.remove(i);
                            }
                        });
                    }
                    if ui.small_button("+ common game ports (UDP 10000/10001/27015)").clicked() {
                        for f in engine2_bridge::net::common_game_ports() {
                            let c = self.settings.active_mut();
                            if !c.port_forwards.contains(&f) {
                                c.port_forwards.push(f);
                            }
                        }
                    }
                });
                ui.end_row();
            });

            ui.separator();
            ui.heading("Audio");
            egui::Grid::new("audio_grid").num_columns(2).show(ui, |ui| {
                ui.label("Enabled");
                let mut a = self.settings.active().audio_enabled;
                ui.checkbox(&mut a, "");
                self.settings.active_mut().audio_enabled = a;
                ui.end_row();
                ui.label("Volume");
                let mut v = self.settings.active().audio_volume;
                ui.add(egui::Slider::new(&mut v, 0u8..=100));
                self.settings.active_mut().audio_volume = v;
                ui.end_row();
            });

            ui.separator();
            ui.heading("Shortcuts (fixed in v0.1)");
            ui.monospace("Ctrl+Alt+S   screenshot");
            ui.monospace("Ctrl+Alt+V   vibration pulse");
            ui.monospace("Ctrl+Alt+Up  volume up (max)");
            ui.monospace("Ctrl+Alt+Down volume down (0)");
            ui.monospace("Right-drag on screen   camera look (via keymap profile)");
            ui.monospace("WASD / mapped keys     movement (via keymap profile)");

            ui.separator();
            ui.heading("Installer");
            egui::Grid::new("inst_grid").num_columns(2).show(ui, |ui| {
                ui.label("Installer ISO");
                let mut iso = self.settings.active().installer_iso.clone().unwrap_or_default();
                ui.add(egui::TextEdit::singleline(&mut iso).desired_width(420.0));
                self.settings.active_mut().installer_iso = if iso.is_empty() { None } else { Some(iso) };
                ui.end_row();
                ui.label("Installed");
                let mut ins = self.settings.active().installed;
                ui.checkbox(&mut ins, "boot from disk (skip ISO)");
                self.settings.active_mut().installed = ins;
                ui.end_row();
            });

            ui.separator();
            ui.heading("Toolchain paths");
            egui::Grid::new("path_grid").num_columns(2).show(ui, |ui| {
                ui.label("qemu-system-x86_64");
                let mut qp = self
                    .settings
                    .qemu_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                ui.add(egui::TextEdit::singleline(&mut qp).desired_width(420.0).hint_text("auto-detect when empty"));
                self.settings.qemu_path = if qp.is_empty() { None } else { Some(std::path::PathBuf::from(qp)) };
                ui.end_row();

                ui.label("adb");
                let mut ap = self
                    .settings
                    .adb_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                ui.add(egui::TextEdit::singleline(&mut ap).desired_width(420.0).hint_text("platform-tools dir or PATH when empty"));
                self.settings.adb_path = if ap.is_empty() { None } else { Some(std::path::PathBuf::from(ap)) };
                ui.end_row();

                ui.label("Extra QEMU args");
                let mut extra = self.settings.active().extra_qemu_args.join(" ");
                ui.add(egui::TextEdit::singleline(&mut extra).desired_width(420.0));
                self.settings.active_mut().extra_qemu_args = extra
                    .split_whitespace()
                    .map(|s| s.to_string())
                    .collect();
                ui.end_row();
            });

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Save settings").clicked() {
                    match self.settings.save() {
                        Ok(()) => {
                            self.save_msg = "Saved".into();
                            self.refresh_env();
                            self.log("Settings saved; environment re-detected");
                        }
                        Err(e) => self.save_msg = format!("Save failed: {e}"),
                    }
                }
                if !self.save_msg.is_empty() {
                    ui.small(&self.save_msg);
                }
                if cfg_changed {
                    ui.small("(unsaved changes)");
                }
            });
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(
                    "Tip: after changing toolchain paths press Save settings so acceleration and device support are re-detected.",
                )
                .weak(),
            );
        });
    }

    // ------------------------------------------------------------------
    // Logs tab
    // ------------------------------------------------------------------

    fn ui_logs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Clear").clicked() {
                self.logs.clear();
            }
            ui.small(format!("{} lines", self.logs.len()));
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for line in &self.logs {
                    ui.monospace(line);
                }
            });
    }
}

fn monospace_qemu(qemu: Option<&std::path::Path>) -> String {
    match qemu {
        Some(p) => format!("qemu: {}", p.display()),
        None => "qemu: NOT FOUND".to_string(),
    }
}

fn gpu_mode_label(mode: GpuMode) -> &'static str {
    match mode {
        GpuMode::Auto => "Auto (recommended)",
        GpuMode::Virgl => "Virgl (host GL, Linux)",
        GpuMode::Virtio2D => "virtio-gpu 2D",
        GpuMode::Software => "Software (slowest)",
    }
}

/// Compact square button used in the right-side control panel.
fn side_btn(ui: &mut egui::Ui, label: &str, tip: &str) -> egui::Response {
    ui.add_sized(
        [58.0, 26.0],
        egui::Button::new(egui::RichText::new(label).size(12.0)),
    )
    .on_hover_text(tip)
}
