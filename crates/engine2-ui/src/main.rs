//! Engine02 - a lightweight Android emulator for low-end PCs, written in Rust.

mod app;
mod tabs;

use eframe::egui;

fn main() -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Engine02 - Rust Android Emulator")
            .with_inner_size([1280.0, 840.0])
            .with_min_inner_size([1024.0, 640.0]),
        ..Default::default()
    };
    // "--autostart" boots the VM immediately after the UI is up; used by the
    // CI verification pipeline and by users who want the emulator to boot
    // straight into Android when opened.
    let autostart = std::env::args().any(|a| a == "--autostart");
    if autostart {
        eprintln!("[engine2] --autostart: booting the VM on startup");
    }
    eframe::run_native(
        "Engine02",
        options,
        Box::new(move |cc| {
            let mut app = Box::new(app::Engine2App::new(cc));
            if autostart {
                app.start_vm();
            }
            app
        }),
    )
}
