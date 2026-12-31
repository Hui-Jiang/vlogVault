#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use vlogvault::ui::VaultApp;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 780.0])
            .with_min_inner_size([920.0, 620.0])
            .with_title("vLogVault · 私密加密录像本"),
        ..Default::default()
    };
    eframe::run_native(
        "vLogVault",
        options,
        Box::new(|cc| Ok(Box::new(VaultApp::new(cc)))),
    )
}
