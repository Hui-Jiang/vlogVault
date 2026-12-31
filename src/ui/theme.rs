//! 界面主题：配色、全局样式与通用控件。
//!
//! 整体方向：深色「保险库」质感 —— 深墨蓝背景 + 分层卡片 + 暖金色主强调色，
//! 统一圆角、描边、间距与按钮状态。

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Frame, Margin, Response, RichText, Sense, Stroke,
    TextWrapMode, TextStyle, Ui, Vec2,
};

// ── 基础色板 ────────────────────────────────────────────────
pub const BG: Color32 = Color32::from_rgb(0x0B, 0x0E, 0x14);
pub const BAR_BG: Color32 = Color32::from_rgb(0x0E, 0x12, 0x1A);
pub const SURFACE: Color32 = Color32::from_rgb(0x13, 0x18, 0x22);
pub const SURFACE_2: Color32 = Color32::from_rgb(0x1A, 0x21, 0x2E);
pub const SURFACE_3: Color32 = Color32::from_rgb(0x22, 0x2B, 0x3C);
pub const INPUT_BG: Color32 = Color32::from_rgb(0x0E, 0x13, 0x1C);
pub const BORDER: Color32 = Color32::from_rgb(0x23, 0x2C, 0x3B);
pub const BORDER_SOFT: Color32 = Color32::from_rgb(0x1B, 0x22, 0x2F);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x35, 0x42, 0x57);

pub const TEXT: Color32 = Color32::from_rgb(0xE9, 0xED, 0xF3);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x9C, 0xA7, 0xB8);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x68, 0x74, 0x88);

pub const ACCENT: Color32 = Color32::from_rgb(0xE9, 0xB4, 0x50);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0xF6, 0xC6, 0x6A);
pub const ACCENT_PRESSED: Color32 = Color32::from_rgb(0xCF, 0x9B, 0x3C);
const ACCENT_RGB: (u8, u8, u8) = (0xE9, 0xB4, 0x50);
/// 主强调色文字 / 图标（在主色深底上）
pub const INK: Color32 = Color32::from_rgb(0x16, 0x11, 0x06);

pub const DANGER: Color32 = Color32::from_rgb(0xEE, 0x6B, 0x73);
pub const DANGER_HOVER: Color32 = Color32::from_rgb(0xF7, 0x86, 0x8D);
pub const DANGER_PRESSED: Color32 = Color32::from_rgb(0xD5, 0x5A, 0x62);
pub const DANGER_SOFT: Color32 = Color32::from_rgb(0x34, 0x1B, 0x21);
pub const DANGER_BORDER: Color32 = Color32::from_rgb(0x6B, 0x2E, 0x37);

pub const WARN: Color32 = Color32::from_rgb(0xE9, 0xA9, 0x4E);
pub const WARN_SOFT: Color32 = Color32::from_rgb(0x33, 0x28, 0x16);
pub const WARN_BORDER: Color32 = Color32::from_rgb(0x68, 0x50, 0x24);

pub const SUCCESS: Color32 = Color32::from_rgb(0x5B, 0xCB, 0x96);
pub const SUCCESS_SOFT: Color32 = Color32::from_rgb(0x15, 0x2E, 0x25);
pub const SUCCESS_BORDER: Color32 = Color32::from_rgb(0x27, 0x56, 0x42);

pub const INFO: Color32 = Color32::from_rgb(0x7F, 0xB3, 0xF2);
pub const AUDIO: Color32 = Color32::from_rgb(0x5B, 0xCB, 0xB4);

pub const STAGE_BG: Color32 = Color32::from_rgb(0x05, 0x08, 0x0D);

// ── 页面宽度 ────────────────────────────────────────────────
pub const PAGE_MAX: f32 = 1040.0;
pub const NARROW_MAX: f32 = 760.0;

pub fn accent_alpha(a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(ACCENT_RGB.0, ACCENT_RGB.1, ACCENT_RGB.2, a)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Warn,
    Danger,
    Success,
}

impl Tone {
    fn colors(self) -> (Color32, Color32, Color32, &'static str) {
        match self {
            Tone::Info => (INFO, Color32::from_rgb(0x14, 0x22, 0x35), Color32::from_rgb(0x26, 0x3B, 0x57), "i"),
            Tone::Warn => (WARN, WARN_SOFT, WARN_BORDER, "!"),
            Tone::Danger => (DANGER, DANGER_SOFT, DANGER_BORDER, "×"),
            Tone::Success => (SUCCESS, SUCCESS_SOFT, SUCCESS_BORDER, "✓"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Primary,
    Secondary,
    Ghost,
    Danger,
    DangerGhost,
}

/// 全局样式：深色主题、配色、字号、控件状态。
pub fn setup_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    let mut v = egui::Visuals::dark();

    v.panel_fill = BG;
    v.window_fill = SURFACE;
    v.window_stroke = Stroke::new(1.0_f32, BORDER);
    v.window_corner_radius = CornerRadius::same(14);
    v.window_shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(130),
    };
    v.menu_corner_radius = CornerRadius::same(10);
    v.extreme_bg_color = INPUT_BG;
    v.faint_bg_color = SURFACE;
    v.code_bg_color = Color32::from_rgb(0x10, 0x15, 0x1F);
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = WARN;
    v.error_fg_color = DANGER;
    v.selection.bg_fill = accent_alpha(70);
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    v.slider_trailing_fill = true;
    v.interact_cursor = Some(egui::CursorIcon::PointingHand);
    v.button_frame = true;

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = SURFACE;
    w.noninteractive.weak_bg_fill = SURFACE;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    w.noninteractive.corner_radius = CornerRadius::same(8);
    w.noninteractive.expansion = 0.0;

    w.inactive.bg_fill = SURFACE_2;
    w.inactive.weak_bg_fill = SURFACE_2;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    w.inactive.corner_radius = CornerRadius::same(8);
    w.inactive.expansion = 0.0;

    w.hovered.bg_fill = SURFACE_3;
    w.hovered.weak_bg_fill = SURFACE_3;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    w.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT);
    w.hovered.corner_radius = CornerRadius::same(8);
    w.hovered.expansion = 0.0;

    w.active.bg_fill = SURFACE_3;
    w.active.weak_bg_fill = SURFACE_3;
    w.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    w.active.fg_stroke = Stroke::new(1.0_f32, TEXT);
    w.active.corner_radius = CornerRadius::same(8);
    w.active.expansion = 0.0;

    w.open.bg_fill = SURFACE_2;
    w.open.weak_bg_fill = SURFACE_2;
    w.open.bg_stroke = Stroke::new(1.0_f32, BORDER);
    w.open.fg_stroke = Stroke::new(1.0_f32, TEXT);
    w.open.corner_radius = CornerRadius::same(8);
    w.open.expansion = 0.0;

    style.visuals = v;
    style.spacing.item_spacing = Vec2::new(10.0, 8.0);
    style.spacing.button_padding = Vec2::new(14.0, 7.0);
    style.spacing.interact_size = Vec2::new(40.0, 34.0);
    style.spacing.window_margin = Margin::same(14);
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.combo_width = 140.0;
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.floating_width = 5.0;
    style.spacing.scroll.floating_allocated_width = 4.0;
    style.text_styles = [
        (TextStyle::Heading, FontId::proportional(24.0)),
        (TextStyle::Body, FontId::proportional(14.0)),
        (TextStyle::Button, FontId::proportional(13.5)),
        (TextStyle::Small, FontId::proportional(12.0)),
        (TextStyle::Monospace, FontId::monospace(12.5)),
    ]
    .into();

    // 固定深色主题，并让系统浅色/深色切换都使用同一套样式，
    // 避免原生控件（输入框、下拉框等）退回浅色默认外观。
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

// ── 基础控件 ────────────────────────────────────────────────

/// 品牌标志：暖金色圆角方块 + 字母 V。
pub fn logo(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let r = (size * 0.30).round() as u8;
    p.rect_filled(rect, CornerRadius::same(r), ACCENT);
    p.rect_stroke(
        rect.shrink(1.0),
        CornerRadius::same(r.saturating_sub(1)),
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 40)),
        egui::StrokeKind::Inside,
    );
    p.text(
        rect.center() + Vec2::new(0.0, -size * 0.02),
        Align2::CENTER_CENTER,
        "V",
        FontId::proportional(size * 0.58),
        INK,
    );
}

/// 统一风格按钮。
pub fn button(ui: &mut Ui, kind: Btn, text: &str, min_width: f32, height: f32) -> Response {
    let (fill, hover, press, stroke, hover_stroke, fg, hover_fg) = match kind {
        Btn::Primary => (
            ACCENT,
            ACCENT_HOVER,
            ACCENT_PRESSED,
            ACCENT,
            ACCENT_HOVER,
            INK,
            INK,
        ),
        Btn::Secondary => (
            SURFACE_2,
            SURFACE_3,
            SURFACE_3,
            BORDER_STRONG,
            Color32::from_rgb(0x4A, 0x5A, 0x73),
            TEXT,
            TEXT,
        ),
        Btn::Ghost => (
            Color32::TRANSPARENT,
            SURFACE_2,
            SURFACE_3,
            Color32::TRANSPARENT,
            Color32::TRANSPARENT,
            TEXT_DIM,
            TEXT,
        ),
        Btn::Danger => (
            DANGER,
            DANGER_HOVER,
            DANGER_PRESSED,
            DANGER,
            DANGER_HOVER,
            Color32::from_rgb(0x1E, 0x0B, 0x0E),
            Color32::from_rgb(0x1E, 0x0B, 0x0E),
        ),
        Btn::DangerGhost => (
            Color32::TRANSPARENT,
            DANGER_SOFT,
            DANGER_SOFT,
            Color32::TRANSPARENT,
            DANGER_BORDER,
            Color32::from_rgb(0xC9, 0x83, 0x88),
            DANGER_HOVER,
        ),
    };

    ui.scope(|ui| {
        let widgets = &mut ui.style_mut().visuals.widgets;
        widgets.inactive.weak_bg_fill = fill;
        widgets.inactive.bg_fill = fill;
        widgets.inactive.bg_stroke = Stroke::new(1.0_f32, stroke);
        widgets.inactive.fg_stroke = Stroke::new(1.0_f32, fg);

        widgets.hovered.weak_bg_fill = hover;
        widgets.hovered.bg_fill = hover;
        widgets.hovered.bg_stroke = Stroke::new(1.0_f32, hover_stroke);
        widgets.hovered.fg_stroke = Stroke::new(1.0_f32, hover_fg);

        widgets.active.weak_bg_fill = press;
        widgets.active.bg_fill = press;
        widgets.active.bg_stroke = Stroke::new(1.0_f32, hover_stroke);
        widgets.active.fg_stroke = Stroke::new(1.0_f32, hover_fg);

        widgets.open.weak_bg_fill = hover;
        widgets.open.bg_fill = hover;
        widgets.open.bg_stroke = Stroke::new(1.0_f32, hover_stroke);
        widgets.open.fg_stroke = Stroke::new(1.0_f32, hover_fg);

        // 禁用态：保留形状，弱化为灰底暗字。
        widgets.noninteractive.weak_bg_fill = SURFACE;
        widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SOFT);
        widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_FAINT);

        if kind == Btn::Ghost || kind == Btn::DangerGhost {
            ui.spacing_mut().button_padding = Vec2::new(10.0, 6.0);
        }
        ui.add(
            egui::Button::new(RichText::new(text).size(13.5))
                .min_size(Vec2::new(min_width, height))
                .corner_radius(9),
        )
    })
    .inner
}

/// 小胶囊标签（状态 / 元信息）。
pub fn chip(ui: &mut Ui, text: &str, fg: Color32, bg: Color32, border: Color32) -> Response {
    Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).color(fg));
        })
        .response
}

/// 类型角标（视频 / 音频）。
pub fn badge(ui: &mut Ui, text: &str, fg: Color32, bg: Color32, border: Color32) -> Response {
    Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).color(fg));
        })
        .response
}

/// 图标块（项目 / 条目卡片左侧）。
pub fn icon_tile(ui: &mut Ui, glyph: &str, color: Color32, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let r = CornerRadius::same((size * 0.26).round() as u8);
    p.rect_filled(rect, r, Color32::from_rgb(0x17, 0x1E, 0x2B));
    p.rect_stroke(rect, r, Stroke::new(1.0_f32, BORDER), egui::StrokeKind::Inside);
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(size * 0.42),
        color,
    );
    resp
}

/// 标准卡片容器。
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_pad(ui, 18.0, add)
}

/// 可自定义内边距的卡片容器。
pub fn card_pad<R>(ui: &mut Ui, pad: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::NONE
        .fill(SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(pad as i8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// 状态横幅（提示 / 警告 / 错误 / 成功）。
pub fn banner(ui: &mut Ui, tone: Tone, text: &str) {
    let (fg, bg, border, glyph) = tone.colors();
    Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(glyph).size(12.5).color(fg).strong());
                ui.add(
                    egui::Label::new(RichText::new(text).size(13.0).color(fg))
                        .wrap_mode(TextWrapMode::Wrap),
                );
            });
        });
}

/// 空状态占位卡片。
pub fn empty_state(ui: &mut Ui, glyph: &str, title: &str) {
    card(ui, |ui| {
        ui.add_space(28.0);
        ui.vertical_centered(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(54.0), Sense::hover());
            let p = ui.painter();
            p.circle_filled(rect.center(), 27.0, SURFACE_2);
            p.circle_stroke(rect.center(), 27.0, Stroke::new(1.0_f32, BORDER));
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                glyph,
                FontId::proportional(21.0),
                TEXT_DIM,
            );
            ui.add_space(14.0);
            ui.label(RichText::new(title).size(16.0).color(TEXT));
        });
        ui.add_space(28.0);
    });
}

/// 统一风格单行输入框。
pub fn text_input(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(RichText::new(hint).color(TEXT_FAINT))
            .desired_width(width)
            .margin(Margin::symmetric(12, 9))
            .text_color(TEXT),
    )
}

/// 在父容器内居中一个固定宽度的区块。
pub fn centered_widget<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let avail = ui.available_size();
    let pad = ((avail.x - width) * 0.5).max(0.0);
    let origin = ui.available_rect_before_wrap().min + Vec2::new(pad, 0.0);
    let max_rect = egui::Rect::from_min_size(origin, Vec2::new(width, avail.y));
    ui.allocate_new_ui(
        egui::UiBuilder::new()
            .max_rect(max_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            ui.set_width(width);
            add(ui)
        },
    )
    .inner
}

/// 居中的最大宽度内容列（保留父容器全部可用高度，供内部滚动区使用）。
pub fn page_column<R>(ui: &mut Ui, max_width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let avail = ui.available_size();
    let width = avail.x.min(max_width);
    let pad = ((avail.x - width) * 0.5).max(0.0);
    let origin = ui.available_rect_before_wrap().min + Vec2::new(pad, 0.0);
    let max_rect = egui::Rect::from_min_size(origin, Vec2::new(width, avail.y));
    ui.allocate_new_ui(
        egui::UiBuilder::new()
            .max_rect(max_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            ui.set_width(width);
            add(ui)
        },
    )
    .inner
}

/// 占满一行、内容靠右排列（用于卡片底部操作栏，避免在滚动区域内被拉伸）。
pub fn actions_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let size = Vec2::new(
        ui.available_width(),
        ui.spacing().interact_size.y.max(34.0),
    );
    ui.allocate_ui_with_layout(
        size,
        egui::Layout::right_to_left(egui::Align::Center),
        add,
    )
    .inner
}

/// 线性进度条（细条，无文字）。
pub fn meter(ui: &mut Ui, fraction: f32, fill: Color32, height: f32, width: f32) {
    let r = (height * 0.5).round().max(1.0) as u8;
    ui.add(
        egui::ProgressBar::new(fraction.clamp(0.0, 1.0))
            .desired_width(width)
            .desired_height(height)
            .fill(fill)
            .corner_radius(r)
            .animate(false),
    );
}
