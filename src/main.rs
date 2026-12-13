#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod protocol;
mod ssh;
mod updater;

use std::sync::Arc;

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/lapivac.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let demo_mode = args.iter().any(|a| a == "--demo");
    let smoke_test = args.iter().any(|a| a == "--smoke-test");

    if smoke_test {
        let map = protocol::MapFrame::demo();
        assert_eq!(protocol::display_crc(b"123456789"), 0x5A74_7C2B);
        assert_eq!(protocol::arm32_uds_sender_elf().len(), 188);
        assert!(!map.beauty_grid.is_empty());
        assert!(!ssh::demo_sounds().is_empty());
        println!(
            "{{\"ok\":true,\"app\":\"LapiVac\",\"version\":\"{}\",\"demo_sounds\":{}}}",
            updater::APP_VERSION,
            ssh::demo_sounds().len()
        );
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("LapiVac · Control local para aspiradoras robot")
        .with_inner_size([1360.0, 840.0])
        .with_min_inner_size([1040.0, 700.0]);

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "LapiVac",
        options,
        Box::new(move |cc| Ok(Box::new(app::LapiVacApp::new(cc, demo_mode)))),
    )
}
