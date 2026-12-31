#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use eframe::egui;
use vlogvault::ui::VaultApp;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 780.0])
            .with_min_inner_size([920.0, 620.0])
            .with_title("vLogVault · 加密录像库")
            .with_icon(Arc::new(app_icon())),
        ..Default::default()
    };
    eframe::run_native(
        "vLogVault",
        options,
        Box::new(|cc| Ok(Box::new(VaultApp::new(cc)))),
    )
}

/// 程序图标：暖金色圆角方块 + 深色字母 V。
fn app_icon() -> egui::IconData {
    const SIZE: u32 = 64;
    const BG: [u8; 3] = [0xE9, 0xB4, 0x50];
    const FG: [u8; 3] = [0x16, 0x11, 0x06];
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let half = SIZE as f32 / 2.0;
    let radius = 18.0_f32;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let qx = (px - half).abs() - (half - radius);
            let qy = (py - half).abs() - (half - radius);
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            let sdf = outside + qx.max(qy).min(0.0) - radius;
            let alpha = (0.5 - sdf).clamp(0.0, 1.0);
            let d1 = seg_dist(px, py, 19.0, 19.0, 32.0, 46.0);
            let d2 = seg_dist(px, py, 32.0, 46.0, 45.0, 19.0);
            let v = (1.0 - (d1.min(d2) - 4.0)).clamp(0.0, 1.0);
            let idx = ((y * SIZE + x) * 4) as usize;
            for c in 0..3 {
                rgba[idx + c] =
                    (BG[c] as f32 + (FG[c] as f32 - BG[c] as f32) * v).round() as u8;
            }
            rgba[idx + 3] = (alpha * 255.0).round() as u8;
        }
    }
    egui::IconData {
        rgba,
        width: SIZE,
        height: SIZE,
    }
}

fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let t = (((px - ax) * vx + (py - ay) * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
    let dx = px - (ax + vx * t);
    let dy = py - (ay + vy * t);
    (dx * dx + dy * dy).sqrt()
}
