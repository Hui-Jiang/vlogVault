use chrono::{DateTime, Local};

/// RGBA8888 帧缓冲（像素顺序 R,G,B,A，alpha 恒为 255）。
#[derive(Debug, Clone)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl RgbaFrame {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0u8; (width as usize) * (height as usize) * 4],
        }
    }

    pub fn from_rgba(width: u32, height: u32, data: Vec<u8>) -> Self {
        Self {
            width,
            height,
            data,
        }
    }

    /// 生成一张用于界面测试的渐变占位帧。
    pub fn synthetic(width: u32, height: u32) -> Self {
        let mut frame = Self::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let idx = ((y * width + x) * 4) as usize;
                let r = (x * 255 / width.max(1)) as u8;
                let g = (y * 255 / height.max(1)) as u8;
                let b = 96u8;
                frame.data[idx] = r;
                frame.data[idx + 1] = g;
                frame.data[idx + 2] = b;
                frame.data[idx + 3] = 255;
            }
        }
        frame
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayPosition {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl OverlayPosition {
    pub fn label(self) -> &'static str {
        match self {
            OverlayPosition::TopLeft => "左上",
            OverlayPosition::TopRight => "右上",
            OverlayPosition::BottomLeft => "左下",
            OverlayPosition::BottomRight => "右下",
        }
    }
}

/// 画面叠加信息配置（烧录进视频画面，预览与录像一致）。
#[derive(Debug, Clone)]
pub struct OverlayConfig {
    pub enabled: bool,
    pub show_date: bool,
    pub show_time: bool,
    pub show_project: bool,
    pub show_rec: bool,
    pub position: OverlayPosition,
    pub font_size: f32,
    /// 文字颜色 RGBA
    pub text_color: [u8; 4],
    /// 背景条颜色 RGBA（含透明度）
    pub background: [u8; 4],
    pub margin: u32,
    pub padding: u32,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            show_date: true,
            show_time: true,
            show_project: true,
            show_rec: false,
            position: OverlayPosition::TopLeft,
            font_size: 28.0,
            text_color: [255, 255, 255, 255],
            background: [0, 0, 0, 150],
            margin: 16,
            padding: 10,
        }
    }
}

/// 文字叠加渲染器：把日期 / 时间 / 项目名称合成进帧像素，再交给编码器。
pub struct OverlayRenderer {
    font: ab_glyph::FontVec,
}

impl OverlayRenderer {
    pub fn from_font_bytes(bytes: Vec<u8>, index: u32) -> Option<Self> {
        let font = ab_glyph::FontVec::try_from_vec_and_index(bytes, index).ok()?;
        Some(Self { font })
    }

    /// 从系统字体加载支持中文的字体（Windows 常见字体列表）。
    pub fn load_system_font() -> Option<Self> {
        let (bytes, idx) = crate::media::font::load_system_cjk_font()?;
        Self::from_font_bytes(bytes, idx)
    }

    fn measure_width(&self, text: &str, font_size: f32) -> f32 {
        use ab_glyph::{Font, ScaleFont};
        let scale = ab_glyph::PxScale::from(font_size);
        let scaled = self.font.as_scaled(scale);
        text.chars()
            .map(|c| {
                let gid = scaled.glyph_id(c);
                scaled.h_advance(gid)
            })
            .sum()
    }

    fn draw_text(&self, frame: &mut RgbaFrame, text: &str, x: f32, baseline: f32, font_size: f32, color: [u8; 4]) {
        use ab_glyph::{Font, Glyph, ScaleFont};
        let scale = ab_glyph::PxScale::from(font_size);
        let scaled = self.font.as_scaled(scale);
        let mut pen_x = x;
        for ch in text.chars() {
            let gid = scaled.glyph_id(ch);
            let glyph = Glyph {
                id: gid,
                scale,
                position: ab_glyph::point(pen_x, baseline),
            };
            if let Some(outlined) = scaled.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, coverage| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    blend_pixel(frame, px, py, color, coverage);
                });
            }
            pen_x += scaled.h_advance(gid);
        }
    }

    /// 把配置的叠加信息合成到 `frame` 上（原地修改像素）。
    pub fn compose(
        &self,
        frame: &mut RgbaFrame,
        cfg: &OverlayConfig,
        project_name: &str,
        now: DateTime<Local>,
    ) {
        if !cfg.enabled || frame.width == 0 || frame.height == 0 {
            return;
        }
        let mut lines: Vec<String> = Vec::new();
        if cfg.show_date {
            lines.push(now.format("%Y-%m-%d").to_string());
        }
        if cfg.show_time {
            lines.push(now.format("%H:%M:%S").to_string());
        }
        if cfg.show_project && !project_name.is_empty() {
            lines.push(project_name.to_string());
        }
        if cfg.show_rec {
            lines.push("REC".to_string());
        }
        if lines.is_empty() {
            return;
        }

        let font_size = cfg.font_size.max(8.0);
        let line_height = font_size * 1.35;
        let text_w = lines
            .iter()
            .map(|l| self.measure_width(l, font_size))
            .fold(0.0f32, f32::max);
        let text_h = line_height * lines.len() as f32;

        let pad = cfg.padding as f32;
        let margin = cfg.margin as f32;
        let box_w = text_w + pad * 2.0;
        let box_h = text_h + pad * 2.0;

        let box_x = match cfg.position {
            OverlayPosition::TopLeft | OverlayPosition::BottomLeft => margin,
            OverlayPosition::TopRight | OverlayPosition::BottomRight => {
                (frame.width as f32 - margin - box_w).max(0.0)
            }
        };
        let box_y = match cfg.position {
            OverlayPosition::TopLeft | OverlayPosition::TopRight => margin,
            OverlayPosition::BottomLeft | OverlayPosition::BottomRight => {
                (frame.height as f32 - margin - box_h).max(0.0)
            }
        };

        fill_rect(
            frame,
            box_x as i32,
            box_y as i32,
            box_w.ceil() as i32,
            box_h.ceil() as i32,
            cfg.background,
        );

        let mut baseline = box_y + pad + font_size * 0.88;
        for line in &lines {
            self.draw_text(frame, line, box_x + pad, baseline, font_size, cfg.text_color);
            baseline += line_height;
        }
    }
}

fn blend_pixel(frame: &mut RgbaFrame, x: i32, y: i32, color: [u8; 4], coverage: f32) {
    if x < 0 || y < 0 || x >= frame.width as i32 || y >= frame.height as i32 {
        return;
    }
    let alpha = (color[3] as f32 / 255.0) * coverage.clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return;
    }
    let idx = (((y as u32) * frame.width + x as u32) * 4) as usize;
    for c in 0..3 {
        let src = color[c] as f32;
        let dst = frame.data[idx + c] as f32;
        frame.data[idx + c] = (src * alpha + dst * (1.0 - alpha)).round().clamp(0.0, 255.0) as u8;
    }
    frame.data[idx + 3] = 255;
}

fn fill_rect(frame: &mut RgbaFrame, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) {
    let alpha = color[3] as f32 / 255.0;
    if alpha <= 0.0 || w <= 0 || h <= 0 {
        return;
    }
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + w).min(frame.width as i32);
    let y1 = (y + h).min(frame.height as i32);
    for py in y0..y1 {
        for px in x0..x1 {
            let idx = (((py as u32) * frame.width + px as u32) * 4) as usize;
            for c in 0..3 {
                let src = color[c] as f32;
                let dst = frame.data[idx + c] as f32;
                frame.data[idx + c] =
                    (src * alpha + dst * (1.0 - alpha)).round().clamp(0.0, 255.0) as u8;
            }
            frame.data[idx + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn test_font() -> Option<(Vec<u8>, u32)> {
        crate::media::font::load_system_cjk_font()
    }

    #[test]
    fn compose_changes_pixels_and_respects_disable() {
        let Some((bytes, idx)) = test_font() else {
            return; // 无系统字体环境跳过
        };
        let renderer = OverlayRenderer::from_font_bytes(bytes, idx).unwrap();
        let cfg = OverlayConfig {
            show_project: true,
            show_rec: true,
            ..Default::default()
        };
        let now = Local.with_ymd_and_hms(2026, 12, 30, 20, 15, 42).unwrap();

        // 关闭时不改任何像素
        let mut frame = RgbaFrame::synthetic(640, 360);
        let before = frame.data.clone();
        renderer.compose(
            &mut frame,
            &OverlayConfig {
                enabled: false,
                ..cfg.clone()
            },
            "测试项目",
            now,
        );
        assert_eq!(frame.data, before);

        // 开启时左上角区域被绘制
        let mut frame = RgbaFrame::synthetic(640, 360);
        renderer.compose(&mut frame, &cfg, "测试项目", now);
        assert_ne!(frame.data, before);
        // 右下角远离叠加区域，像素保持原样
        let corner_idx = ((340 * 640 + 620) * 4) as usize;
        assert_eq!(&frame.data[corner_idx..corner_idx + 4], &before[corner_idx..corner_idx + 4]);
    }

    #[test]
    fn position_bottom_right_draws_in_bottom_right() {
        let Some((bytes, idx)) = test_font() else {
            return;
        };
        let renderer = OverlayRenderer::from_font_bytes(bytes, idx).unwrap();
        let cfg = OverlayConfig {
            position: OverlayPosition::BottomRight,
            ..Default::default()
        };
        let now = Local.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
        let mut frame = RgbaFrame::new(640, 360);
        renderer.compose(&mut frame, &cfg, "P", now);
        // 左上角区域应为空（全透明 0）
        assert!(frame.data[..400].iter().all(|&b| b == 0));
        // 右下角应有绘制像素
        assert!(frame.data.iter().any(|&b| b != 0));
    }
}
