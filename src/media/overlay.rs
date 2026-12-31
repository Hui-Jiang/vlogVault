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

/// 画面叠加信息配置（烧录进视频画面，预览与录像一致）。
///
/// 固定版式：日期左上角、时间右上角、项目名称左下角，字号默认 50，
/// 白字 + 半透明黑底。
#[derive(Debug, Clone)]
pub struct OverlayConfig {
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
            font_size: 50.0,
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

    fn draw_label(
        &self,
        frame: &mut RgbaFrame,
        text: &str,
        box_x: f32,
        box_y: f32,
        font_size: f32,
        cfg: &OverlayConfig,
    ) {
        if text.is_empty() {
            return;
        }
        let pad = cfg.padding as f32;
        let line_height = font_size * 1.35;
        let box_w = self.measure_width(text, font_size) + pad * 2.0;
        let box_h = line_height + pad * 2.0;
        fill_rect(
            frame,
            box_x.round() as i32,
            box_y.round() as i32,
            box_w.ceil() as i32,
            box_h.ceil() as i32,
            cfg.background,
        );
        self.draw_text(
            frame,
            text,
            box_x + pad,
            box_y + pad + font_size * 0.88,
            font_size,
            cfg.text_color,
        );
    }

    /// 把叠加信息合成到 `frame` 上（原地修改像素）：
    /// 日期左上角、时间右上角、项目名称左下角。
    pub fn compose(
        &self,
        frame: &mut RgbaFrame,
        cfg: &OverlayConfig,
        project_name: &str,
        now: DateTime<Local>,
    ) {
        if frame.width == 0 || frame.height == 0 {
            return;
        }
        let font_size = cfg.font_size.max(8.0);
        let pad = cfg.padding as f32;
        let margin = cfg.margin as f32;
        let box_h = font_size * 1.35 + pad * 2.0;
        let frame_w = frame.width as f32;
        let frame_h = frame.height as f32;

        // 日期：左上角
        let date = now.format("%Y-%m-%d").to_string();
        self.draw_label(frame, &date, margin, margin, font_size, cfg);

        // 时间：右上角
        let time = now.format("%H:%M:%S").to_string();
        let time_w = self.measure_width(&time, font_size) + pad * 2.0;
        let time_x = (frame_w - margin - time_w).max(0.0);
        self.draw_label(frame, &time, time_x, margin, font_size, cfg);

        // 项目名称：左下角
        if !project_name.is_empty() {
            let project_y = (frame_h - margin - box_h).max(0.0);
            self.draw_label(frame, project_name, margin, project_y, font_size, cfg);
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

    fn ink_in(frame: &RgbaFrame, x0: u32, y0: u32, x1: u32, y1: u32) -> bool {
        for y in y0..y1.min(frame.height) {
            for x in x0..x1.min(frame.width) {
                let idx = ((y * frame.width + x) * 4) as usize;
                if frame.data[idx..idx + 4] != [0, 0, 0, 0] {
                    return true;
                }
            }
        }
        false
    }

    #[test]
    fn compose_places_date_time_and_project() {
        let Some((bytes, idx)) = test_font() else {
            return; // 无系统字体环境跳过
        };
        let renderer = OverlayRenderer::from_font_bytes(bytes, idx).unwrap();
        let cfg = OverlayConfig::default();
        assert_eq!(cfg.font_size, 50.0);
        let now = Local.with_ymd_and_hms(2026, 12, 30, 20, 15, 42).unwrap();
        let mut frame = RgbaFrame::new(1280, 720);
        renderer.compose(&mut frame, &cfg, "测试项目", now);

        // 日期在左上角、时间在右上角、项目名称在左下角
        assert!(ink_in(&frame, 0, 0, 600, 150), "左上角应有日期");
        assert!(ink_in(&frame, 880, 0, 1280, 150), "右上角应有时间");
        assert!(ink_in(&frame, 0, 500, 600, 720), "左下角应有项目名");
        // 右下角不应有叠加内容
        assert!(!ink_in(&frame, 880, 500, 1280, 720), "右下角应为空");
    }
}
