use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, RichText, Stroke,
};

use crate::crypto::passphrase::{self, StrengthLevel, WORD_COUNT};
use crate::media::{
    start_playback, OverlayConfig, OverlayPosition, PlaybackSession, PreviewSession,
};
use crate::ui::theme::{self, Btn, Tone};
use crate::vault::{item_file_name, ItemId, ItemKind, MediaItem, ProjectId, Vault};
use zeroize::Zeroize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Start,
    CreateVault,
    Unlock,
    Projects,
    ProjectDetail(ProjectId),
    Record(ProjectId),
    Player(ItemId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CreatePhase {
    Enter,
    Confirm,
}

pub struct VaultApp {
    screen: Screen,
    vault: Option<Vault>,
    vault_dir: String,

    create_words: [String; WORD_COUNT],
    create_confirm: [String; WORD_COUNT],
    create_phase: CreatePhase,
    create_error: Option<String>,

    unlock_words: [String; WORD_COUNT],
    unlock_error: Option<String>,
    failed_attempts: u32,
    cooldown_until: Option<Instant>,

    new_project_name: String,
    project_error: Option<String>,
    rename_target: Option<(ProjectId, String)>,
    delete_confirm: Option<ProjectId>,
    delete_item_confirm: Option<u32>,

    overlay: OverlayConfig,
    preview_texture: Option<egui::TextureHandle>,
    preview_session: Option<PreviewSession>,
    playback: Option<PlaybackSession>,
    player_texture: Option<egui::TextureHandle>,
    record_error: Option<String>,

    last_activity: Instant,
    auto_lock_secs: u64,
    status: Option<String>,
}

impl VaultApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_fonts(&cc.egui_ctx);
        theme::setup_style(&cc.egui_ctx);
        let default_dir = default_vault_dir();
        Self {
            screen: Screen::Start,
            vault: None,
            vault_dir: default_dir,
            create_words: empty_words(),
            create_confirm: empty_words(),
            create_phase: CreatePhase::Enter,
            create_error: None,
            unlock_words: empty_words(),
            unlock_error: None,
            failed_attempts: 0,
            cooldown_until: None,
            new_project_name: String::new(),
            project_error: None,
            rename_target: None,
            delete_confirm: None,
            delete_item_confirm: None,
            overlay: OverlayConfig::default(),
            preview_texture: None,
            preview_session: None,
            playback: None,
            player_texture: None,
            record_error: None,
            last_activity: Instant::now(),
            auto_lock_secs: 5 * 60,
            status: None,
        }
    }

    fn stop_sessions(&mut self) {
        self.preview_session.take();
        self.playback.take();
        self.preview_texture = None;
        self.player_texture = None;
    }

    fn lock(&mut self, reason: &str) {
        self.stop_sessions();
        self.vault = None;
        self.screen = Screen::Unlock;
        self.unlock_words = empty_words();
        self.unlock_error = None;
        self.failed_attempts = 0;
        self.cooldown_until = None;
        self.rename_target = None;
        self.delete_confirm = None;
        self.status = Some(reason.to_string());
        self.last_activity = Instant::now();
    }

    fn go_projects(&mut self) {
        self.preview_session.take();
        self.playback.take();
        self.preview_texture = None;
        self.player_texture = None;
        self.rename_target = None;
        self.delete_confirm = None;
        self.new_project_name.clear();
        self.project_error = None;
        self.screen = Screen::Projects;
    }

    // ── 顶栏 / 状态栏 ────────────────────────────────────────

    fn top_bar(&mut self, ctx: &egui::Context) {
        let vault_dir = self.vault.as_ref().map(|v| v.dir().display().to_string());
        let remaining = self
            .auto_lock_secs
            .saturating_sub(self.last_activity.elapsed().as_secs());
        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::NONE
                    .fill(theme::BAR_BG)
                    .inner_margin(Margin::symmetric(24, 0)),
            )
            .show(ctx, |ui| {
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    theme::logo(ui, 32.0);
                    ui.add_space(8.0);
                    ui.label(RichText::new("vLogVault").size(19.0).color(theme::TEXT));
                    ui.add_space(4.0);
                    ui.label(RichText::new("私密加密录像本").size(12.5).color(theme::TEXT_DIM));
                    if let Some(dir) = &vault_dir {
                        ui.add_space(14.0);
                        theme::chip(
                            ui,
                            &format!("保险箱 · {}", dir),
                            theme::TEXT_DIM,
                            theme::SURFACE,
                            theme::BORDER,
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if theme::button(ui, Btn::Secondary, "立即锁定", 84.0, 30.0).clicked() {
                                self.lock("已手动锁定");
                            }
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(format!(
                                    "{:02}:{:02} 后自动上锁",
                                    remaining / 60,
                                    remaining % 60
                                ))
                                .size(12.5)
                                .color(theme::TEXT_DIM),
                            );
                        });
                    } else {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new("本地离线  ·  AES-256")
                                    .size(12.5)
                                    .color(theme::TEXT_FAINT),
                            );
                        });
                    }
                });
                ui.add_space(12.0);
                let rect = ui.max_rect();
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom() - 0.5,
                    Stroke::new(1.0_f32, theme::BORDER_SOFT),
                );
            });
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        let Some(status) = self.status.clone() else {
            return;
        };
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::NONE
                    .fill(theme::BAR_BG)
                    .inner_margin(Margin::symmetric(24, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("●").size(8.0).color(theme::ACCENT));
                    ui.label(RichText::new(&status).size(12.5).color(theme::TEXT_DIM));
                });
            });
    }

    // ── 首页 ────────────────────────────────────────────────

    fn ui_start(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                theme::page_column(ui, 820.0, |ui| {
                    let top = (ui.available_height() * 0.09).clamp(28.0, 84.0);
                    ui.add_space(top);
                    ui.vertical_centered(|ui| {
                        theme::logo(ui, 62.0);
                        ui.add_space(20.0);
                        ui.label(RichText::new("私密加密录像本").size(32.0).color(theme::TEXT));
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(
                                "自己录、自己看。按项目归类，画面带日期时间水印，音视频全程加密、不落明文。",
                            )
                            .size(14.0)
                            .color(theme::TEXT_DIM),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(
                                "AES-256 分块加密   ·   明文不落盘   ·   离线可用   ·   可随身携带",
                            )
                            .size(12.5)
                            .color(theme::ACCENT),
                        );
                    });
                    ui.add_space(34.0);
                    theme::centered_widget(ui, 434.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        ui.horizontal(|ui| {
                            if theme::button(ui, Btn::Primary, "创建新保险箱", 210.0, 46.0)
                                .clicked()
                            {
                                self.create_words = empty_words();
                                self.create_confirm = empty_words();
                                self.create_phase = CreatePhase::Enter;
                                self.create_error = None;
                                self.screen = Screen::CreateVault;
                            }
                            if theme::button(ui, Btn::Secondary, "打开已有保险箱", 210.0, 46.0)
                                .clicked()
                            {
                                self.unlock_words = empty_words();
                                self.unlock_error = None;
                                self.failed_attempts = 0;
                                self.cooldown_until = None;
                                self.status = None;
                                self.screen = Screen::Unlock;
                            }
                        });
                    });
                    ui.add_space(34.0);
                    theme::centered_widget(ui, 620.0, |ui| {
                        theme::card(ui, |ui| {
                            ui.label(
                                RichText::new("保险箱文件夹").size(12.5).color(theme::TEXT_DIM),
                            );
                            ui.add_space(6.0);
                            theme::text_input(
                                ui,
                                &mut self.vault_dir,
                                "vault 文件夹路径",
                                ui.available_width(),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("默认位于程序所在目录的 vault 文件夹，可改为任意可写路径。")
                                    .size(12.0)
                                    .color(theme::TEXT_FAINT),
                            );
                        });
                    });
                    ui.add_space(48.0);
                });
            });
    }

    // ── 创建保险箱 ──────────────────────────────────────────

    fn ui_create_vault(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                theme::page_column(ui, theme::NARROW_MAX + 20.0, |ui| {
                    ui.add_space(22.0);
                    if theme::button(ui, Btn::Ghost, "← 返回", 0.0, 30.0).clicked() {
                        self.wipe_create_inputs();
                        self.screen = Screen::Start;
                    }
                    ui.add_space(12.0);
                    ui.label(RichText::new("创建保险箱").size(26.0).color(theme::TEXT));
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("设置 9 个词组成的唯一口令。口令只存在于你的记忆里，应用不保存、不上传。")
                            .size(13.5)
                            .color(theme::TEXT_DIM),
                    );
                    ui.add_space(18.0);
                    theme::banner(
                        ui,
                        Tone::Warn,
                        "口令丢失 = 数据永久无法恢复（无后门、无找回）；口令创建时设定一次，不可修改。",
                    );
                    ui.add_space(14.0);
                    theme::card(ui, |ui| {
                        ui.label(RichText::new("存放位置").size(12.5).color(theme::TEXT_DIM));
                        ui.add_space(6.0);
                        theme::text_input(
                            ui,
                            &mut self.vault_dir,
                            "vault 文件夹路径",
                            ui.available_width(),
                        );
                    });
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        match self.create_phase {
                            CreatePhase::Enter => {
                                let _ = theme::chip(
                                    ui,
                                    "1 · 输入口令",
                                    theme::INK,
                                    theme::ACCENT,
                                    theme::ACCENT,
                                );
                                ui.add_space(4.0);
                                let _ = theme::chip(
                                    ui,
                                    "2 · 确认口令",
                                    theme::TEXT_FAINT,
                                    theme::SURFACE,
                                    theme::BORDER,
                                );
                            }
                            CreatePhase::Confirm => {
                                let _ = theme::chip(
                                    ui,
                                    "1 · 输入口令",
                                    theme::SUCCESS,
                                    theme::SUCCESS_SOFT,
                                    theme::SUCCESS_BORDER,
                                );
                                ui.add_space(4.0);
                                let _ = theme::chip(
                                    ui,
                                    "2 · 确认口令",
                                    theme::INK,
                                    theme::ACCENT,
                                    theme::ACCENT,
                                );
                            }
                        }
                    });
                    ui.add_space(10.0);
                    theme::card(ui, |ui| match self.create_phase {
                        CreatePhase::Enter => {
                            ui.label(
                                RichText::new("请自己构思 9 个词并逐词输入（应用不生成、不推荐、不提供词表）")
                                    .size(13.0)
                                    .color(theme::TEXT_DIM),
                            );
                            ui.add_space(12.0);
                            word_inputs(ui, "create_words", &mut self.create_words);
                            ui.add_space(14.0);
                            let report = passphrase::estimate_strength(&self.create_words);
                            strength_ui(ui, &report);
                            ui.add_space(16.0);
                            if theme::button(ui, Btn::Primary, "下一步：确认口令  →", 200.0, 40.0)
                                .clicked()
                            {
                                self.create_error = None;
                                match passphrase::build(&self.create_words) {
                                    Ok(_) => {
                                        self.create_confirm = empty_words();
                                        self.create_phase = CreatePhase::Confirm;
                                    }
                                    Err(e) => self.create_error = Some(e.to_string()),
                                }
                            }
                        }
                        CreatePhase::Confirm => {
                            ui.label(
                                RichText::new("请再逐词输入一遍全部 9 个词，确认没有手误")
                                    .size(13.0)
                                    .color(theme::TEXT_DIM),
                            );
                            ui.add_space(12.0);
                            word_inputs(ui, "create_confirm", &mut self.create_confirm);
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                if theme::button(ui, Btn::Primary, "创建保险箱", 150.0, 40.0)
                                    .clicked()
                                {
                                    self.create_error = None;
                                    match (
                                        passphrase::build(&self.create_words),
                                        passphrase::build(&self.create_confirm),
                                    ) {
                                        (Ok(a), Ok(b)) => {
                                            if a != b {
                                                self.create_error = Some(
                                                    "两次输入的口令不一致，请重试".to_string(),
                                                );
                                            } else {
                                                let result = Vault::create(
                                                    Path::new(&self.vault_dir),
                                                    &self.create_words,
                                                );
                                                match result {
                                                    Ok(vault) => {
                                                        self.wipe_create_inputs();
                                                        self.unlock_error = None;
                                                        self.vault = Some(vault);
                                                        self.status =
                                                            Some("保险箱已创建".to_string());
                                                        self.last_activity = Instant::now();
                                                        self.go_projects();
                                                    }
                                                    Err(e) => {
                                                        self.create_error =
                                                            Some(format!("创建失败：{}", e))
                                                    }
                                                }
                                            }
                                        }
                                        (Err(e), _) => self.create_error = Some(e.to_string()),
                                        (_, Err(e)) => self.create_error = Some(e.to_string()),
                                    }
                                }
                                ui.add_space(8.0);
                                if theme::button(ui, Btn::Secondary, "返回修改", 110.0, 40.0)
                                    .clicked()
                                {
                                    self.create_phase = CreatePhase::Enter;
                                    self.create_error = None;
                                }
                            });
                        }
                    });
                    if let Some(err) = &self.create_error {
                        ui.add_space(12.0);
                        theme::banner(ui, Tone::Danger, err);
                    }
                    ui.add_space(28.0);
                });
            });
    }

    fn wipe_create_inputs(&mut self) {
        for w in self.create_words.iter_mut() {
            w.zeroize();
        }
        for w in self.create_confirm.iter_mut() {
            w.zeroize();
        }
    }

    // ── 解锁 ────────────────────────────────────────────────

    fn ui_unlock(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                theme::page_column(ui, 820.0, |ui| {
                    ui.add_space(26.0);
                    ui.vertical_centered(|ui| {
                        theme::logo(ui, 46.0);
                    });
                    ui.add_space(14.0);
                    theme::centered_widget(ui, 700.0, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new("解锁保险箱").size(25.0).color(theme::TEXT));
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("逐词输入你的 9 个词口令")
                                    .size(13.0)
                                    .color(theme::TEXT_DIM),
                            );
                        });
                        ui.add_space(18.0);
                        theme::card(ui, |ui| {
                            ui.label(
                                RichText::new("保险箱文件夹").size(12.5).color(theme::TEXT_DIM),
                            );
                            ui.add_space(6.0);
                            theme::text_input(
                                ui,
                                &mut self.vault_dir,
                                "vault 文件夹路径",
                                ui.available_width(),
                            );
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new("口令（9 个词）").size(12.5).color(theme::TEXT_DIM),
                            );
                            ui.add_space(10.0);
                            word_inputs(ui, "unlock_words", &mut self.unlock_words);
                            ui.add_space(16.0);

                            let now = Instant::now();
                            let cooldown_left = self
                                .cooldown_until
                                .map(|until| until.saturating_duration_since(now))
                                .unwrap_or_default();
                            let cooling = cooldown_left > Duration::ZERO;
                            if cooling {
                                theme::banner(
                                    ui,
                                    Tone::Warn,
                                    &format!(
                                        "连续失败 {} 次，请 {} 秒后再试",
                                        self.failed_attempts,
                                        cooldown_left.as_secs() + 1
                                    ),
                                );
                                ui.add_space(12.0);
                            }

                            ui.horizontal(|ui| {
                                let clicked = ui
                                    .add_enabled_ui(!cooling, |ui| {
                                        theme::button(ui, Btn::Primary, "解锁", 180.0, 42.0)
                                    })
                                    .inner
                                    .clicked();
                                if clicked {
                                    self.unlock_error = None;
                                    match Vault::open(
                                        Path::new(&self.vault_dir),
                                        &self.unlock_words,
                                    ) {
                                        Ok(vault) => {
                                            for w in self.unlock_words.iter_mut() {
                                                w.zeroize();
                                            }
                                            self.unlock_words = empty_words();
                                            self.failed_attempts = 0;
                                            self.cooldown_until = None;
                                            self.vault = Some(vault);
                                            self.status = None;
                                            self.last_activity = Instant::now();
                                            self.go_projects();
                                        }
                                        Err(e) => {
                                            self.failed_attempts += 1;
                                            let secs = (self.failed_attempts as u64)
                                                .pow(2)
                                                .min(30)
                                                .max(1);
                                            self.cooldown_until =
                                                Some(Instant::now() + Duration::from_secs(secs));
                                            self.unlock_error = Some(e.to_string());
                                        }
                                    }
                                }
                                ui.add_space(8.0);
                                if theme::button(ui, Btn::Ghost, "← 返回首页", 0.0, 42.0)
                                    .clicked()
                                {
                                    self.unlock_error = None;
                                    self.screen = Screen::Start;
                                }
                            });
                            if let Some(err) = &self.unlock_error {
                                ui.add_space(12.0);
                                theme::banner(ui, Tone::Danger, err);
                            }
                        });
                    });
                    ui.add_space(30.0);
                });
            });
    }

    // ── 项目列表 ────────────────────────────────────────────

    fn ui_projects(&mut self, ui: &mut egui::Ui) {
        let Some(vault) = self.vault.as_ref() else {
            self.lock("保险箱已锁定");
            return;
        };
        let rows: Vec<(ProjectId, String, usize, u64, i64)> = vault
            .index()
            .projects
            .iter()
            .map(|p| {
                (
                    p.id,
                    p.name.clone(),
                    vault.index().items_of(p.id).len(),
                    vault.index().total_duration_ms(p.id),
                    p.updated_at,
                )
            })
            .collect();
        let total_items: usize = rows.iter().map(|r| r.2).sum();
        let total_ms: u64 = rows.iter().map(|r| r.3).sum();

        theme::page_column(ui, theme::PAGE_MAX, |ui| {
            ui.add_space(24.0);
            ui.label(RichText::new("项目").size(26.0).color(theme::TEXT));
            ui.add_space(5.0);
            ui.label(
                RichText::new(format!(
                    "共 {} 个项目 · {} 个条目 · 总时长 {}",
                    rows.len(),
                    total_items,
                    fmt_duration(total_ms)
                ))
                .size(13.0)
                .color(theme::TEXT_DIM),
            );
            ui.add_space(16.0);

            theme::card(ui, |ui| {
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 136.0).max(160.0);
                    theme::text_input(ui, &mut self.new_project_name, "新项目名称", w);
                    ui.add_space(6.0);
                    if theme::button(ui, Btn::Primary, "＋ 新建项目", 116.0, 36.0).clicked() {
                        let name = self.new_project_name.clone();
                        match self.vault.as_mut().unwrap().create_project(&name) {
                            Ok(_) => {
                                self.new_project_name.clear();
                                self.project_error = None;
                                self.status = Some("项目已创建".to_string());
                            }
                            Err(e) => self.project_error = Some(e.to_string()),
                        }
                    }
                });
            });
            if let Some(err) = &self.project_error {
                ui.add_space(12.0);
                theme::banner(ui, Tone::Danger, err);
            }
            ui.add_space(10.0);

            // 删除项目确认框
            if let Some(pid) = self.delete_confirm {
                let info = rows.iter().find(|r| r.0 == pid).cloned();
                if let Some((_, name, count, _, _)) = info {
                    egui::Frame::NONE
                        .fill(theme::DANGER_SOFT)
                        .stroke(Stroke::new(1.0_f32, theme::DANGER_BORDER))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("!").size(13.0).color(theme::DANGER));
                                ui.label(
                                    RichText::new(format!(
                                        "确认删除项目「{}」及其中全部 {} 个条目？对应的 .enc 文件会一并删除，不可恢复。",
                                        name, count
                                    ))
                                    .size(13.0)
                                    .color(theme::WARN),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if theme::button(ui, Btn::Danger, "确认删除", 92.0, 30.0)
                                        .clicked()
                                    {
                                        if let Err(e) =
                                            self.vault.as_mut().unwrap().delete_project(pid)
                                        {
                                            self.project_error = Some(e.to_string());
                                        } else {
                                            self.status = Some("项目已删除".to_string());
                                        }
                                        self.delete_confirm = None;
                                    }
                                    ui.add_space(4.0);
                                    if theme::button(ui, Btn::Secondary, "取消", 68.0, 30.0)
                                        .clicked()
                                    {
                                        self.delete_confirm = None;
                                    }
                                });
                            });
                        });
                    ui.add_space(10.0);
                } else {
                    self.delete_confirm = None;
                }
            }

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if rows.is_empty() {
                        theme::empty_state(
                            ui,
                            "◆",
                            "还没有项目",
                            "在上方输入名称并新建项目，进入后即可开始录制加密录像。",
                        );
                        return;
                    }
                    let mut rename_save: Option<(ProjectId, String)> = None;
                    let mut rename_cancel = false;
                    for (id, name, count, total_ms, updated_at) in rows {
                        let is_renaming =
                            matches!(&self.rename_target, Some((rid, _)) if *rid == id);
                        theme::card(ui, |ui| {
                            if is_renaming {
                                let mut buf = self
                                    .rename_target
                                    .as_ref()
                                    .map(|(_, b)| b.clone())
                                    .unwrap_or_default();
                                let mut save = false;
                                let mut cancel = false;
                                ui.label(
                                    RichText::new("重命名项目").size(12.5).color(theme::TEXT_DIM),
                                );
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    theme::text_input(ui, &mut buf, "项目名称", 300.0);
                                    if theme::button(ui, Btn::Primary, "保存", 80.0, 36.0)
                                        .clicked()
                                    {
                                        save = true;
                                    }
                                    if theme::button(ui, Btn::Secondary, "取消", 80.0, 36.0)
                                        .clicked()
                                    {
                                        cancel = true;
                                    }
                                });
                                if save {
                                    rename_save = Some((id, buf));
                                }
                                if cancel {
                                    rename_cancel = true;
                                }
                            } else {
                                ui.horizontal(|ui| {
                                    theme::icon_tile(ui, "◆", theme::ACCENT, 44.0);
                                    ui.add_space(4.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(&name).size(17.0).color(theme::TEXT),
                                        );
                                        ui.add_space(3.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "{} 个条目 · 总时长 {} · 更新于 {}",
                                                count,
                                                fmt_duration(total_ms),
                                                fmt_ts(updated_at)
                                            ))
                                            .size(12.5)
                                            .color(theme::TEXT_DIM),
                                        );
                                    });
                                });
                                ui.add_space(12.0);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if theme::button(ui, Btn::DangerGhost, "删除", 0.0, 30.0)
                                        .clicked()
                                    {
                                        self.delete_confirm = Some(id);
                                    }
                                    if theme::button(ui, Btn::Ghost, "重命名", 0.0, 30.0)
                                        .clicked()
                                    {
                                        self.rename_target = Some((id, name.clone()));
                                    }
                                    if theme::button(ui, Btn::Secondary, "● 开始录制", 112.0, 32.0)
                                        .clicked()
                                    {
                                        self.screen = Screen::Record(id);
                                    }
                                    if theme::button(ui, Btn::Primary, "进入项目  →", 120.0, 32.0)
                                        .clicked()
                                    {
                                        self.delete_item_confirm = None;
                                        self.screen = Screen::ProjectDetail(id);
                                    }
                                });
                            }
                        });
                        ui.add_space(10.0);
                    }
                    if let Some((id, new_name)) = rename_save {
                        match self.vault.as_mut().unwrap().rename_project(id, &new_name) {
                            Ok(()) => {
                                self.rename_target = None;
                                self.status = Some("项目已重命名".to_string());
                            }
                            Err(e) => self.project_error = Some(e.to_string()),
                        }
                    }
                    if rename_cancel {
                        self.rename_target = None;
                    }
                });
            ui.add_space(16.0);
        });
    }

    // ── 项目详情 ────────────────────────────────────────────

    fn ui_project_detail(&mut self, ui: &mut egui::Ui, project_id: ProjectId) {
        let Some(vault) = self.vault.as_ref() else {
            self.lock("保险箱已锁定");
            return;
        };
        let Some(project) = vault.index().project(project_id).cloned() else {
            self.go_projects();
            return;
        };
        let items: Vec<MediaItem> = vault
            .index()
            .items_of(project_id)
            .into_iter()
            .cloned()
            .collect();
        let total_ms = vault.index().total_duration_ms(project_id);

        theme::page_column(ui, theme::PAGE_MAX, |ui| {
            ui.add_space(22.0);
            if theme::button(ui, Btn::Ghost, "← 项目列表", 0.0, 30.0).clicked() {
                self.delete_item_confirm = None;
                self.go_projects();
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&project.name).size(26.0).color(theme::TEXT));
                    ui.add_space(5.0);
                    ui.label(
                        RichText::new(format!(
                            "{} 个条目 · 总时长 {} · 创建于 {}",
                            items.len(),
                            fmt_duration(total_ms),
                            fmt_ts(project.created_at)
                        ))
                        .size(13.0)
                        .color(theme::TEXT_DIM),
                    );
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new("拍摄/录音内容将直接加密保存到当前项目")
                            .size(12.0)
                            .color(theme::TEXT_FAINT),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::button(ui, Btn::Primary, "● 开始录制", 136.0, 40.0).clicked() {
                        self.screen = Screen::Record(project_id);
                    }
                });
            });
            ui.add_space(16.0);

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if items.is_empty() {
                        theme::empty_state(
                            ui,
                            "◎",
                            "该项目还没有内容",
                            "点击右上角「开始录制」，录完后会自动加密保存到这里。",
                        );
                        return;
                    }
                    for item in &items {
                        let (kind_fg, kind_bg, kind_border) = kind_colors(item.kind);
                        theme::card(ui, |ui| {
                            ui.horizontal(|ui| {
                                let glyph = match item.kind {
                                    ItemKind::Video => "▶",
                                    ItemKind::Audio => "♪",
                                };
                                theme::icon_tile(ui, glyph, kind_fg, 46.0);
                                ui.add_space(4.0);
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        let _ = theme::badge(
                                            ui,
                                            item.kind.label(),
                                            kind_fg,
                                            kind_bg,
                                            kind_border,
                                        );
                                        ui.label(
                                            RichText::new(&item.title)
                                                .size(15.5)
                                                .color(theme::TEXT),
                                        );
                                    });
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(format!(
                                            "时长 {} · 大小 {} · {}",
                                            fmt_duration(item.duration_ms),
                                            fmt_size(item.size_bytes),
                                            fmt_ts(item.created_at)
                                        ))
                                        .size(12.5)
                                        .color(theme::TEXT_DIM),
                                    );
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new(&item.file_name)
                                            .size(11.5)
                                            .color(theme::TEXT_FAINT)
                                            .monospace(),
                                    );
                                });
                            });
                            ui.add_space(12.0);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if self.delete_item_confirm != Some(item.id) {
                                    if theme::button(ui, Btn::DangerGhost, "删除", 0.0, 30.0)
                                        .clicked()
                                    {
                                        self.delete_item_confirm = Some(item.id);
                                    }
                                }
                                if theme::button(ui, Btn::Primary, "▶ 播放", 104.0, 34.0).clicked() {
                                    self.start_playback_click(item.id);
                                }
                            });
                            if self.delete_item_confirm == Some(item.id) {
                                ui.add_space(10.0);
                                egui::Frame::NONE
                                    .fill(theme::DANGER_SOFT)
                                    .stroke(Stroke::new(1.0_f32, theme::DANGER_BORDER))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(12, 8))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(
                                                    "确认删除该条目及其 .enc 文件？不可恢复。",
                                                )
                                                .size(12.5)
                                                .color(theme::WARN),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if theme::button(
                                                        ui,
                                                        Btn::Danger,
                                                        "确认删除",
                                                        92.0,
                                                        28.0,
                                                    )
                                                    .clicked()
                                                    {
                                                        match self
                                                            .vault
                                                            .as_mut()
                                                            .unwrap()
                                                            .delete_item(item.id)
                                                        {
                                                            Ok(()) => {
                                                                self.status =
                                                                    Some("条目已删除".to_string())
                                                            }
                                                            Err(e) => {
                                                                self.status = Some(format!(
                                                                    "删除失败：{}",
                                                                    e
                                                                ))
                                                            }
                                                        }
                                                        self.delete_item_confirm = None;
                                                    }
                                                    ui.add_space(4.0);
                                                    if theme::button(
                                                        ui,
                                                        Btn::Secondary,
                                                        "取消",
                                                        68.0,
                                                        28.0,
                                                    )
                                                    .clicked()
                                                    {
                                                        self.delete_item_confirm = None;
                                                    }
                                                },
                                            );
                                        });
                                    });
                            }
                        });
                        ui.add_space(10.0);
                    }
                });
            ui.add_space(16.0);
        });
    }

    // ── 录制 ────────────────────────────────────────────────

    fn ui_record(&mut self, ui: &mut egui::Ui, project_id: ProjectId) {
        let Some(vault) = self.vault.as_ref() else {
            self.lock("保险箱已锁定");
            return;
        };
        let Some(project) = vault.index().project(project_id).cloned() else {
            self.go_projects();
            return;
        };

        let need_new = match &self.preview_session {
            Some(s) => s.project_name != project.name,
            None => true,
        };
        if need_new {
            self.preview_session = Some(PreviewSession::start(
                project.name.clone(),
                self.overlay.clone(),
            ));
            self.record_error = None;
        }
        if let Some(s) = &self.preview_session {
            if let Ok(mut g) = s.overlay_cfg.lock() {
                *g = self.overlay.clone();
            }
        }

        let (camera_ok, camera_error, audio_ok, audio_error, level, dims, is_recording, rec_elapsed) = {
            let s = self.preview_session.as_ref().unwrap();
            (
                s.camera_ok,
                s.camera_error.clone(),
                s.audio_ok,
                s.audio_error.clone(),
                s.audio_level(),
                s.video_dims(),
                s.is_recording(),
                s.recording_elapsed_ms(),
            )
        };

        theme::page_column(ui, theme::PAGE_MAX, |ui| {
            ui.add_space(22.0);
            if theme::button(ui, Btn::Ghost, "← 返回项目", 0.0, 30.0).clicked() {
                if self
                    .preview_session
                    .as_ref()
                    .map(|s| s.is_recording())
                    .unwrap_or(false)
                {
                    self.stop_recording_and_commit(project_id);
                }
                self.preview_session.take();
                self.preview_texture = None;
                self.screen = Screen::ProjectDetail(project_id);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!("录制 · {}", project.name))
                            .size(24.0)
                            .color(theme::TEXT),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("拍摄/录音内容将直接加密保存到项目「{}」", project.name))
                            .size(13.0)
                            .color(theme::TEXT_DIM),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if is_recording {
                        let _ = theme::chip(
                            ui,
                            &format!("● REC  {}", fmt_duration(rec_elapsed.unwrap_or(0))),
                            Color32::from_rgb(0xFF, 0xE3, 0xE5),
                            Color32::from_rgb(0x5A, 0x1B, 0x22),
                            theme::DANGER_BORDER,
                        );
                    } else if audio_ok {
                        let _ = theme::chip(
                            ui,
                            "● 就绪",
                            theme::SUCCESS,
                            theme::SURFACE_2,
                            theme::BORDER,
                        );
                    }
                });
            });
            ui.add_space(14.0);
            if !camera_ok {
                theme::banner(
                    ui,
                    Tone::Warn,
                    &format!(
                        "未检测到摄像头，自动切换为纯音频录制（录音本）。{}",
                        camera_error.clone().unwrap_or_default()
                    ),
                );
                ui.add_space(10.0);
            }
            if !audio_ok {
                theme::banner(
                    ui,
                    Tone::Danger,
                    &format!(
                        "未检测到可用麦克风，无法录制：{}",
                        audio_error.clone().unwrap_or_default()
                    ),
                );
                ui.add_space(10.0);
            }
            ui.add_space(4.0);

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(388.0);
                    // 叠加配置
                    theme::card(ui, |ui| {
                        ui.label(RichText::new("画面信息叠加").size(15.0).color(theme::TEXT));
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new("烧录进视频画面 · 预览与录像所见即所得")
                                .size(12.0)
                                .color(theme::TEXT_FAINT),
                        );
                        ui.add_space(12.0);
                        ui.add_enabled_ui(!is_recording, |ui| {
                            ui.checkbox(
                                &mut self.overlay.enabled,
                                RichText::new("启用叠加").size(13.5),
                            );
                            ui.add_enabled_ui(self.overlay.enabled, |ui| {
                                ui.add_space(2.0);
                                ui.checkbox(
                                    &mut self.overlay.show_date,
                                    RichText::new("日期（YYYY-MM-DD）").size(13.0),
                                );
                                ui.checkbox(
                                    &mut self.overlay.show_time,
                                    RichText::new("时间（HH:MM:SS，实时更新）").size(13.0),
                                );
                                ui.checkbox(
                                    &mut self.overlay.show_project,
                                    RichText::new("项目名称").size(13.0),
                                );
                                ui.checkbox(
                                    &mut self.overlay.show_rec,
                                    RichText::new("REC 标识").size(13.0),
                                );
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("位置").size(12.5).color(theme::TEXT_DIM),
                                    );
                                    egui::ComboBox::from_id_salt("overlay_pos")
                                        .width(150.0)
                                        .selected_text(
                                            RichText::new(self.overlay.position.label()).size(13.0),
                                        )
                                        .show_ui(ui, |ui| {
                                            for pos in [
                                                OverlayPosition::TopLeft,
                                                OverlayPosition::TopRight,
                                                OverlayPosition::BottomLeft,
                                                OverlayPosition::BottomRight,
                                            ] {
                                                ui.selectable_value(
                                                    &mut self.overlay.position,
                                                    pos,
                                                    pos.label(),
                                                );
                                            }
                                        });
                                });
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Slider::new(&mut self.overlay.font_size, 12.0..=64.0)
                                        .text("字号"),
                                );
                                ui.add_space(2.0);
                                let mut tc = egui::Color32::from_rgba_unmultiplied(
                                    self.overlay.text_color[0],
                                    self.overlay.text_color[1],
                                    self.overlay.text_color[2],
                                    self.overlay.text_color[3],
                                );
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("文字颜色").size(12.5).color(theme::TEXT_DIM),
                                    );
                                    if ui.color_edit_button_srgba(&mut tc).changed() {
                                        self.overlay.text_color = tc.to_array();
                                    }
                                });
                                let mut bg = egui::Color32::from_rgba_unmultiplied(
                                    self.overlay.background[0],
                                    self.overlay.background[1],
                                    self.overlay.background[2],
                                    self.overlay.background[3],
                                );
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("背景条颜色")
                                            .size(12.5)
                                            .color(theme::TEXT_DIM),
                                    );
                                    if ui.color_edit_button_srgba(&mut bg).changed() {
                                        self.overlay.background = bg.to_array();
                                    }
                                });
                            });
                        });
                        if is_recording {
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new("录制中不可修改叠加配置")
                                    .size(12.0)
                                    .color(theme::TEXT_FAINT),
                            );
                        }
                    });
                    ui.add_space(14.0);
                    // 麦克风与录制控制
                    theme::card(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("麦克风").size(15.0).color(theme::TEXT));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(if audio_ok { "已连接" } else { "不可用" })
                                        .size(12.0)
                                        .color(if audio_ok {
                                            theme::SUCCESS
                                        } else {
                                            theme::DANGER
                                        }),
                                );
                            });
                        });
                        ui.add_space(10.0);
                        ui.label(RichText::new("实时音量").size(12.0).color(theme::TEXT_FAINT));
                        ui.add_space(5.0);
                        let lv = (level.sqrt() * 3.0).clamp(0.0, 1.0);
                        let fill = if is_recording {
                            theme::DANGER
                        } else {
                            theme::AUDIO
                        };
                        let w = ui.available_width();
                        theme::meter(ui, lv, fill, 8.0, w);
                        ui.add_space(16.0);
                        if is_recording {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("●").size(10.0).color(theme::DANGER));
                                ui.label(
                                    RichText::new("正在录制").size(13.5).color(theme::TEXT),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "已录 {}",
                                            fmt_duration(rec_elapsed.unwrap_or(0))
                                        ))
                                        .size(13.0)
                                        .color(theme::TEXT_DIM),
                                    );
                                });
                            });
                            ui.add_space(10.0);
                            let bw = ui.available_width();
                            if theme::button(ui, Btn::Danger, "■ 停止录制", bw, 42.0).clicked() {
                                self.stop_recording_and_commit(project_id);
                            }
                        } else {
                            let bw = ui.available_width();
                            let clicked = ui
                                .add_enabled_ui(audio_ok, |ui| {
                                    theme::button(ui, Btn::Primary, "● 开始录制", bw, 42.0)
                                })
                                .inner
                                .clicked();
                            if clicked {
                                self.start_recording_click(project_id);
                            }
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("停止后条目自动加密保存到当前项目")
                                    .size(12.0)
                                    .color(theme::TEXT_FAINT),
                            );
                        }
                        if let Some(e) = &self.record_error {
                            ui.add_space(10.0);
                            theme::banner(ui, Tone::Danger, e);
                        }
                    });
                });
                ui.add_space(18.0);
                ui.vertical(|ui| {
                    let right_w = ui.available_width();
                    ui.set_width(right_w);
                    ui.label(RichText::new("实时预览").size(15.0).color(theme::TEXT));
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new("已合成叠加层，与录制内容一致")
                            .size(12.0)
                            .color(theme::TEXT_FAINT),
                    );
                    ui.add_space(10.0);
                    self.update_record_preview(ui.ctx());
                    theme::card_pad(ui, 12.0, |ui| {
                        if let Some(tex) = &self.preview_texture {
                            let w = ui.available_width();
                            let ratio = tex.size()[1] as f32 / tex.size()[0].max(1) as f32;
                            let resp = ui.add(
                                egui::Image::new(egui::load::SizedTexture::new(
                                    tex.id(),
                                    egui::vec2(w, w * ratio),
                                ))
                                .corner_radius(10.0),
                            );
                            if is_recording {
                                let badge = egui::Rect::from_min_size(
                                    resp.rect.min + egui::vec2(12.0, 12.0),
                                    egui::vec2(116.0, 26.0),
                                );
                                let p = ui.painter();
                                p.rect_filled(badge, 8.0, Color32::from_black_alpha(170));
                                p.circle_filled(
                                    badge.left_center() + egui::vec2(14.0, 0.0),
                                    4.0,
                                    theme::DANGER,
                                );
                                p.text(
                                    badge.left_center() + egui::vec2(26.0, 0.0),
                                    Align2::LEFT_CENTER,
                                    format!(
                                        "REC {}",
                                        fmt_duration(rec_elapsed.unwrap_or(0))
                                    ),
                                    FontId::proportional(12.5),
                                    theme::TEXT,
                                );
                            }
                        } else {
                            let w = ui.available_width();
                            let h = w * 9.0 / 16.0;
                            let (rect, _) =
                                ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
                            let p = ui.painter();
                            p.rect_filled(rect, 10.0, theme::STAGE_BG);
                            p.rect_stroke(
                                rect,
                                10.0,
                                Stroke::new(1.0_f32, theme::BORDER_SOFT),
                                egui::StrokeKind::Inside,
                            );
                            p.text(
                                rect.center(),
                                Align2::CENTER_CENTER,
                                "等待摄像头画面…（无摄像头时仅录音频）",
                                FontId::proportional(13.0),
                                theme::TEXT_DIM,
                            );
                        }
                    });
                    if camera_ok && dims.0 > 0 {
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(format!(
                                "{}×{} · 30 fps · H.264 (Media Foundation) + AAC 96 kbps 单声道",
                                dims.0, dims.1
                            ))
                            .size(12.0)
                            .color(theme::TEXT_FAINT),
                        );
                    }
                });
            });
            ui.add_space(24.0);
        });
    }

    fn start_recording_click(&mut self, _project_id: ProjectId) {
        self.record_error = None;
        let Some(vault) = self.vault.as_mut() else {
            return;
        };
        let item_id = vault.allocate_item_id();
        let key = vault.file_key_for(item_id);
        let dir = vault.dir().to_path_buf();
        let Some(session) = self.preview_session.as_mut() else {
            self.record_error = Some("预览会话未启动".to_string());
            return;
        };
        if let Err(e) = session.start_recording(&dir, &key, item_id) {
            self.record_error = Some(e);
        }
    }

    fn stop_recording_and_commit(&mut self, project_id: ProjectId) -> bool {
        let result = {
            let Some(session) = self.preview_session.as_mut() else {
                return false;
            };
            if !session.is_recording() {
                return false;
            }
            match session.stop_recording() {
                Ok(r) => r,
                Err(e) => {
                    self.record_error = Some(e);
                    return false;
                }
            }
        };
        let Some(vault) = self.vault.as_mut() else {
            return false;
        };
        let item = MediaItem {
            id: result.item_id,
            project_id,
            kind: if result.has_video {
                ItemKind::Video
            } else {
                ItemKind::Audio
            },
            title: format!("录制 {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S")),
            created_at: chrono::Utc::now().timestamp(),
            duration_ms: result.duration_ms,
            size_bytes: result.size_bytes,
            file_name: item_file_name(result.item_id),
            thumbnail_png: None,
        };
        match vault.commit_new_item(item) {
            Ok(()) => {
                self.status = Some(format!("已保存到项目（{}）", fmt_duration(result.duration_ms)));
                self.record_error = None;
                true
            }
            Err(e) => {
                self.record_error = Some(format!("保存条目失败：{e}"));
                false
            }
        }
    }

    fn update_record_preview(&mut self, ctx: &egui::Context) {
        let Some(session) = &self.preview_session else {
            return;
        };
        let frame = session.preview.lock().ok().and_then(|g| g.clone());
        let Some(frame) = frame else {
            return;
        };
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [frame.width as usize, frame.height as usize],
            &frame.data,
        );
        match &mut self.preview_texture {
            Some(tex) => tex.set(image, egui::TextureOptions::LINEAR),
            None => {
                self.preview_texture =
                    Some(ctx.load_texture("record_preview", image, egui::TextureOptions::LINEAR));
            }
        }
    }

    fn start_playback_click(&mut self, item_id: ItemId) {
        self.playback.take();
        self.player_texture = None;
        let plain = {
            let Some(vault) = self.vault.as_ref() else {
                return;
            };
            match vault.read_item_plain(item_id) {
                Ok(p) => p,
                Err(e) => {
                    self.status = Some(format!("读取条目失败：{e}"));
                    return;
                }
            }
        };
        match start_playback(plain) {
            Ok(pb) => {
                self.playback = Some(pb);
                self.status = Some("开始回放".to_string());
                self.screen = Screen::Player(item_id);
            }
            Err(e) => {
                self.status = Some(format!("无法开始回放：{e}"));
            }
        }
    }

    // ── 回放 ────────────────────────────────────────────────

    fn ui_player(&mut self, ui: &mut egui::Ui, item_id: ItemId) {
        let Some(vault) = self.vault.as_ref() else {
            self.lock("保险箱已锁定");
            return;
        };
        let Some(item) = vault.index().item(item_id).cloned() else {
            self.go_projects();
            return;
        };

        theme::page_column(ui, theme::PAGE_MAX, |ui| {
            ui.add_space(22.0);
            if theme::button(ui, Btn::Ghost, "← 返回项目", 0.0, 30.0).clicked() {
                self.playback.take();
                self.player_texture = None;
                self.screen = Screen::ProjectDetail(item.project_id);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let (kind_fg, kind_bg, kind_border) = kind_colors(item.kind);
                let _ = theme::chip(ui, item.kind.label(), kind_fg, kind_bg, kind_border);
                ui.add_space(2.0);
                ui.label(RichText::new(&item.title).size(21.0).color(theme::TEXT));
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "{} · {}",
                        fmt_duration(item.duration_ms),
                        fmt_size(item.size_bytes)
                    ))
                    .size(13.0)
                    .color(theme::TEXT_DIM),
                );
            });
            ui.add_space(14.0);

            let snapshot = self.playback.as_ref().map(|pb| {
                (
                    pb.has_video,
                    pb.is_finished(),
                    pb.position_ms
                        .load(std::sync::atomic::Ordering::Relaxed),
                    pb.duration_ms.max(1),
                    pb.error_text(),
                    pb.frame.lock().ok().and_then(|g| g.clone()),
                )
            });
            let Some((has_video, finished, pos, dur, err, frame)) = snapshot else {
                theme::empty_state(
                    ui,
                    "◇",
                    "未在播放",
                    "请从项目列表选择一条录像开始回放。",
                );
                return;
            };
            if let Some(err) = err {
                theme::banner(ui, Tone::Warn, &err);
                ui.add_space(10.0);
            }
            if has_video {
                if let Some(frame) = frame {
                    if frame.width > 0 && frame.height > 0 {
                        let image = egui::ColorImage::from_rgba_unmultiplied(
                            [frame.width as usize, frame.height as usize],
                            &frame.data,
                        );
                        match &mut self.player_texture {
                            Some(tex) => tex.set(image, egui::TextureOptions::LINEAR),
                            None => {
                                self.player_texture = Some(ui.ctx().load_texture(
                                    "player_frame",
                                    image,
                                    egui::TextureOptions::LINEAR,
                                ));
                            }
                        }
                    }
                }
                let avail_w = ui.available_width();
                let avail_h = (ui.available_height() - 190.0).max(200.0);
                if let Some(tex) = &self.player_texture {
                    let tw = tex.size()[0].max(1) as f32;
                    let th = tex.size()[1].max(1) as f32;
                    let ratio = th / tw;
                    let mut w = avail_w;
                    let mut h = w * ratio;
                    if h > avail_h {
                        h = avail_h;
                        w = h / ratio.max(0.01);
                    }
                    theme::centered_widget(ui, w, |ui| {
                        ui.add(
                            egui::Image::new(egui::load::SizedTexture::new(
                                tex.id(),
                                egui::vec2(w, h),
                            ))
                            .corner_radius(12.0),
                        );
                    });
                } else {
                    let h = (avail_w * 9.0 / 16.0).min(avail_h);
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(avail_w, h), egui::Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(rect, 12.0, theme::STAGE_BG);
                    p.rect_stroke(
                        rect,
                        12.0,
                        Stroke::new(1.0_f32, theme::BORDER_SOFT),
                        egui::StrokeKind::Inside,
                    );
                    p.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        "等待视频画面…",
                        FontId::proportional(14.0),
                        theme::TEXT_DIM,
                    );
                }
            } else {
                let avail_w = ui.available_width();
                let h = 220.0_f32.min((ui.available_height() - 190.0).max(200.0));
                let (rect, _) = ui.allocate_exact_size(egui::vec2(avail_w, h), egui::Sense::hover());
                let p = ui.painter();
                p.rect_filled(rect, 12.0, theme::STAGE_BG);
                p.rect_stroke(
                    rect,
                    12.0,
                    Stroke::new(1.0_f32, theme::BORDER_SOFT),
                    egui::StrokeKind::Inside,
                );
                let c = rect.center();
                p.circle_filled(c + egui::vec2(0.0, -30.0), 26.0, Color32::from_rgb(0x12, 0x2A, 0x2A));
                p.text(
                    c + egui::vec2(0.0, -30.0),
                    Align2::CENTER_CENTER,
                    "♪",
                    FontId::proportional(22.0),
                    theme::AUDIO,
                );
                p.text(
                    c + egui::vec2(0.0, 16.0),
                    Align2::CENTER_CENTER,
                    "纯音频内容",
                    FontId::proportional(16.0),
                    theme::TEXT,
                );
                p.text(
                    c + egui::vec2(0.0, 38.0),
                    Align2::CENTER_CENTER,
                    &item.title,
                    FontId::proportional(12.5),
                    theme::TEXT_DIM,
                );
            }
            ui.add_space(14.0);
            theme::card_pad(ui, 16.0, |ui| {
                let frac = (pos as f32 / dur as f32).clamp(0.0, 1.0);
                let w = ui.available_width();
                theme::meter(ui, frac, theme::ACCENT, 8.0, w);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(fmt_duration(pos))
                            .size(12.5)
                            .color(theme::TEXT),
                    );
                    ui.label(RichText::new("/").size(12.5).color(theme::TEXT_FAINT));
                    ui.label(
                        RichText::new(fmt_duration(dur))
                            .size(12.5)
                            .color(theme::TEXT_FAINT),
                    );
                    if finished {
                        ui.add_space(8.0);
                        let _ = theme::chip(
                            ui,
                            "✓ 播放结束",
                            theme::SUCCESS,
                            theme::SUCCESS_SOFT,
                            theme::SUCCESS_BORDER,
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if theme::button(ui, Btn::Secondary, "■ 停止并返回", 128.0, 32.0)
                            .clicked()
                        {
                            self.playback.take();
                            self.player_texture = None;
                            self.screen = Screen::ProjectDetail(item.project_id);
                        }
                    });
                });
            });
            ui.add_space(24.0);
        });
    }
}

impl eframe::App for VaultApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.vault.is_some() {
            let active = ctx.input(|i| !i.events.is_empty() || i.pointer.any_down());
            if active {
                self.last_activity = Instant::now();
            }
            if self.last_activity.elapsed().as_secs() >= self.auto_lock_secs {
                self.lock("闲置超时，已自动上锁");
            }
        }

        self.top_bar(ctx);
        self.status_bar(ctx);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG)
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| match self.screen {
                Screen::Start => self.ui_start(ui),
                Screen::CreateVault => self.ui_create_vault(ui),
                Screen::Unlock => self.ui_unlock(ui),
                Screen::Projects => self.ui_projects(ui),
                Screen::ProjectDetail(pid) => self.ui_project_detail(ui, pid),
                Screen::Record(pid) => self.ui_record(ui, pid),
                Screen::Player(iid) => self.ui_player(ui, iid),
            });

        // 播放中刷新更频繁，其余场景刷新倒计时/预览时间即可
        let playing = matches!(self.screen, Screen::Player(_)) && self.playback.is_some();
        ctx.request_repaint_after(Duration::from_millis(if playing { 33 } else { 250 }));
    }
}

fn kind_colors(kind: ItemKind) -> (Color32, Color32, Color32) {
    match kind {
        ItemKind::Video => (
            theme::INFO,
            Color32::from_rgb(0x15, 0x23, 0x36),
            Color32::from_rgb(0x28, 0x3D, 0x59),
        ),
        ItemKind::Audio => (
            theme::AUDIO,
            Color32::from_rgb(0x11, 0x2B, 0x2A),
            Color32::from_rgb(0x22, 0x47, 0x44),
        ),
    }
}

fn configure_fonts(ctx: &egui::Context) {
    if let Some((bytes, index)) = crate::media::font::load_system_cjk_font() {
        let mut fonts = egui::FontDefinitions::default();
        let mut fd = egui::FontData::from_owned(bytes);
        fd.index = index;
        fonts.font_data.insert("cjk".to_owned(), fd.into());
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "cjk".to_owned());
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push("cjk".to_owned());
        ctx.set_fonts(fonts);
    }
}

fn empty_words() -> [String; WORD_COUNT] {
    std::array::from_fn(|_| String::new())
}

fn default_vault_dir() -> String {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("vault").to_string_lossy().into_owned()
}

fn word_inputs(ui: &mut egui::Ui, id_source: &str, words: &mut [String; WORD_COUNT]) {
    let content_w = ui.available_width();
    let col_text_w = ((content_w - 32.0) / 3.0 - 24.0).clamp(110.0, 250.0);
    egui::Grid::new(format!("{id_source}_grid"))
        .num_columns(3)
        .spacing([16.0, 12.0])
        .show(ui, |ui| {
            for i in 0..WORD_COUNT {
                let id = egui::Id::new((id_source, i));
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!("词 {}", i + 1))
                            .size(11.5)
                            .color(theme::TEXT_FAINT),
                    );
                    ui.add_space(4.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut words[i])
                            .id(id)
                            .hint_text(RichText::new("输入").color(theme::TEXT_FAINT))
                            .desired_width(col_text_w)
                            .margin(Margin::symmetric(10, 8))
                            .text_color(theme::TEXT),
                    );
                    let mut advance = false;
                    if resp.changed() {
                        if let Some(pos) = words[i].find(char::is_whitespace) {
                            let first = words[i][..pos].trim().to_string();
                            let rest = words[i][pos..].trim().to_string();
                            words[i] = first;
                            if !rest.is_empty() && i + 1 < WORD_COUNT {
                                if words[i + 1].trim().is_empty() {
                                    words[i + 1] = rest;
                                } else {
                                    words[i + 1] = format!("{} {}", rest, words[i + 1].trim());
                                }
                            }
                            advance = true;
                        }
                    }
                    if resp.lost_focus() && ui.input(|inp| inp.key_pressed(egui::Key::Enter)) {
                        advance = true;
                    }
                    if advance && i + 1 < WORD_COUNT {
                        ui.memory_mut(|m| m.request_focus(egui::Id::new((id_source, i + 1))));
                    }
                });
                if i % 3 == 2 {
                    ui.end_row();
                }
            }
        });
}

fn strength_ui(ui: &mut egui::Ui, report: &passphrase::StrengthReport) {
    let color = match report.level {
        StrengthLevel::Weak => theme::DANGER,
        StrengthLevel::Fair => theme::WARN,
        StrengthLevel::Good => theme::SUCCESS,
        StrengthLevel::Strong => theme::ACCENT,
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("口令强度").size(12.5).color(theme::TEXT_DIM));
        ui.label(
            RichText::new(report.level.label())
                .size(12.5)
                .color(color)
                .strong(),
        );
        ui.label(
            RichText::new(format!("粗略估算约 {:.0} bit", report.estimated_bits))
                .size(12.0)
                .color(theme::TEXT_FAINT),
        );
    });
    ui.add_space(6.0);
    let w = ui.available_width().min(420.0);
    let frac = (report.estimated_bits / 120.0).clamp(0.06, 1.0);
    theme::meter(ui, frac, color, 6.0, w);
    if !report.hints.is_empty() {
        ui.add_space(6.0);
        for hint in &report.hints {
            ui.label(
                RichText::new(format!("· {}", hint))
                    .size(12.0)
                    .color(theme::TEXT_FAINT),
            );
        }
    }
}

fn fmt_duration(ms: u64) -> String {
    let total_secs = ms / 1000;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{}:{:02}", m, s)
    }
}

fn fmt_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}

fn fmt_ts(ts: i64) -> String {
    match chrono::DateTime::from_timestamp(ts, 0) {
        Some(utc) => utc
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string(),
        None => "-".to_string(),
    }
}
