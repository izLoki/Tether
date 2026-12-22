#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use tether::app;

fn main() -> eframe::Result {
    // `tether hook <agent> [event]`: run by agent hooks. Reports and exits; no window.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("hook") {
        tether::agents::hook::run(&args[2..]);
        return Ok(());
    }
    tether::crashlog::install();
    let recovered = tether::recovery::recovered_at(&args).is_some();
    if recovered {
        // Give a resetting driver a moment before asking it for a new device.
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("tether")
        .with_inner_size([1360.0, 840.0])
        .with_min_inner_size([760.0, 480.0])
        .with_transparent(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let res = eframe::run_native(
        "tether",
        options,
        Box::new(move |cc| {
            let mut app = app::TetherApp::new(cc)?;
            if recovered {
                app.restore_last_session(&cc.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    );
    if let Err(ref e) = res {
        tether::crashlog::record_fatal("eframe::run_native", e);
    }
    res
}
