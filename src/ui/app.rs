use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, RichText, Stroke,
};

use crate::crypto::passphrase::{self, WORD_COUNT};
use crate::media::{
    start_playback, OverlayConfig, PlaybackSession, PreviewSession,
};
use crate::ui::theme::{self, Btn, Tone};
use crate::vault::{item_file_name, ItemId, ItemKind, MediaItem, ProjectId, Vault};
use zeroize::Zeroize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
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

    preview_texture: Option<egui::TextureHandle>,
    preview_session: Option<PreviewSession>,
    playback: Option<PlaybackSession>,
    player_texture: Option<egui::TextureHandle>,
    record_error: Option<String>,
    record_notice: Option<String>,

    last_activity: Instant,
    auto_lock_secs: u64,
    status: Option<String>,
}

impl VaultApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_fonts(&cc.egui_ctx);
        theme::setup_style(&cc.egui_ctx);
        let default_dir = default_vault_dir();
        let vault_exists = Path::new(&default_dir).join(crate::vault::META_FILE).exists();
        Self {
            screen: if vault_exists {
                Screen::Unlock
            } else {
                Screen::CreateVault
            },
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
            preview_texture: None,
            preview_session: None,
            playback: None,
            player_texture: None,
            record_error: None,
            record_notice: None,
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
        self.record_notice = None;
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

    // ── 状态栏 ──────────────────────────────────────────────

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

    // ── 创建保险箱 ──────────────────────────────────────────

    fn ui_create_vault(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                theme::page_column(ui, theme::NARROW_MAX + 20.0, |ui| {
                    ui.add_space(28.0);
                    ui.label(RichText::new("创建保险箱").size(26.0).color(theme::TEXT));
                    ui.add_space(18.0);
                    theme::banner(
                        ui,
                        Tone::Warn,
                        "口令丢失 = 数据永久无法恢复；口令创建时设定一次，不可修改。",
                    );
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
                                RichText::new("建议输入 9 个容易记住的英文单词，例如：apple")
                                    .size(12.5)
                                    .color(theme::TEXT_DIM),
                            );
                            ui.add_space(10.0);
                            word_inputs(ui, "create_words", &mut self.create_words);
                            ui.add_space(16.0);
                            let ready = all_words_filled(&self.create_words);
                            let clicked = ui
                                .add_enabled_ui(ready, |ui| {
                                    theme::button(ui, Btn::Primary, "下一步：确认口令  →", 200.0, 40.0)
                                })
                                .inner
                                .clicked();
                            if clicked {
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
                            word_inputs(ui, "create_confirm", &mut self.create_confirm);
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                let ready = all_words_filled(&self.create_confirm);
                                let clicked = ui
                                    .add_enabled_ui(ready, |ui| {
                                        theme::button(ui, Btn::Primary, "创建保险箱", 150.0, 40.0)
                                    })
                                    .inner
                                    .clicked();
                                if clicked {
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
                        });
                        ui.add_space(18.0);
                        theme::card(ui, |ui| {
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
                                let ready = all_words_filled(&self.unlock_words);
                                let clicked = ui
                                    .add_enabled_ui(!cooling && ready, |ui| {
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
        theme::page_column(ui, theme::PAGE_MAX, |ui| {
            ui.add_space(24.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("项目").size(26.0).color(theme::TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::button(ui, Btn::Secondary, "立即锁定", 92.0, 32.0).clicked() {
                        self.lock("已手动锁定");
                    }
                    ui.add_space(10.0);
                    let remaining = self
                        .auto_lock_secs
                        .saturating_sub(self.last_activity.elapsed().as_secs());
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
            });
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
                        theme::empty_state(ui, "◆", "还没有项目");
                        return;
                    }
                    let mut rename_save: Option<(ProjectId, String)> = None;
                    let mut rename_cancel = false;
                    for (id, name, count, total_ms, updated_at) in rows {
                        let is_renaming =
                            matches!(&self.rename_target, Some((rid, _)) if *rid == id);
                        theme::card(ui, |ui| {
                            if is_renaming {
                                let mut save = false;
                                let mut cancel = false;
                                ui.label(
                                    RichText::new("重命名项目").size(12.5).color(theme::TEXT_DIM),
                                );
                                ui.add_space(8.0);
                                if let Some((_, buf)) = self.rename_target.as_mut() {
                                    ui.horizontal(|ui| {
                                        let resp =
                                            theme::text_input(ui, buf, "项目名称", 300.0);
                                        if resp.lost_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                        {
                                            save = true;
                                        }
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
                                }
                                if save {
                                    if let Some((rid, buf)) = &self.rename_target {
                                        rename_save = Some((*rid, buf.clone()));
                                    }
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
                                theme::actions_row(ui, |ui| {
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
                        theme::empty_state(ui, "◎", "该项目还没有内容");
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
                            theme::actions_row(ui, |ui| {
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
                OverlayConfig::default(),
            ));
            self.record_error = None;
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
                self.record_notice = None;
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
            if let Some(msg) = &self.record_notice {
                theme::banner(ui, Tone::Success, msg);
                ui.add_space(10.0);
            }
            ui.add_space(4.0);

            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(388.0);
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
        self.record_notice = None;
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
                let msg = format!(
                    "录制已完成，已保存到项目（{}）",
                    fmt_duration(result.duration_ms)
                );
                self.status = Some(msg.clone());
                self.record_error = None;
                self.record_notice = Some(msg);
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
                theme::empty_state(ui, "◇", "未在播放");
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

        self.status_bar(ctx);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG)
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| match self.screen {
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
    let gap = 14.0_f32;
    let label_h = 18.0_f32;
    let label_gap = 4.0_f32;
    let field_h = 36.0_f32;
    let row_gap = 10.0_f32;
    let content_w = ui.available_width();
    let field_w = ((content_w - gap * 2.0) / 3.0).floor().max(80.0);
    let row_h = label_h + label_gap + field_h;
    let grid_w = field_w * 3.0 + gap * 2.0;
    let grid_h = row_h * 3.0 + row_gap * 2.0;
    let (grid_rect, _) = ui.allocate_exact_size(egui::vec2(grid_w, grid_h), egui::Sense::hover());

    for i in 0..WORD_COUNT {
        let row = i / 3;
        let col = i % 3;
        let cell_x = grid_rect.min.x + col as f32 * (field_w + gap);
        let cell_y = grid_rect.min.y + row as f32 * (row_h + row_gap);
        ui.painter().text(
            egui::pos2(cell_x + 2.0, cell_y + label_h * 0.5),
            Align2::LEFT_CENTER,
            format!("词 {}", i + 1),
            FontId::proportional(11.5),
            theme::TEXT_FAINT,
        );
        let field_rect = egui::Rect::from_min_size(
            egui::pos2(cell_x, cell_y + label_h + label_gap),
            egui::vec2(field_w, field_h),
        );
        let id = egui::Id::new((id_source, i));
        let resp = ui.put(
            field_rect,
            egui::TextEdit::singleline(&mut words[i])
                .id(id)
                .hint_text(RichText::new("输入").color(theme::TEXT_FAINT))
                .password(true)
                .desired_width(field_w)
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
    }
}

fn all_words_filled(words: &[String; WORD_COUNT]) -> bool {
    words.iter().all(|w| !w.trim().is_empty())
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
