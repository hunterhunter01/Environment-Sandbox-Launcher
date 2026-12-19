//! Application shell: window, sidebar, page routing, notices, persistence glue.

use super::launch::LaunchState;
use super::theme::{self, Palette};
use crate::models::{builtin_presets, LogEntry, Preset, Settings, Store, Theme};
use eframe::egui::{self, Align, Layout, Margin, RichText};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Launch,
    Presets,
    Logs,
    Settings,
    About,
}

impl Page {
    pub fn parse(s: &str) -> Option<Page> {
        Some(match s {
            "launch" => Page::Launch,
            "presets" => Page::Presets,
            "logs" => Page::Logs,
            "settings" => Page::Settings,
            "about" => Page::About,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Error,
}

pub struct Notice {
    pub kind: NoticeKind,
    pub text: String,
    pub at: Instant,
}

/// Start-up options (also used to drive the screenshot harness).
#[derive(Default, Clone)]
pub struct Options {
    pub page: Option<Page>,
    /// Press "Run in Sandbox" once at start-up (real execution).
    pub autorun: bool,
}

pub struct App {
    pub page: Page,
    pub settings: Settings,
    pub presets: Vec<Preset>,
    pub logs: Vec<LogEntry>,
    pub store: Store,
    pub launch: LaunchState,
    pub notice: Option<Notice>,
    pub pal: Palette,
    applied_theme: Option<Theme>,
    // page-local widgets state
    pub preset_name: String,
    pub preset_include_command: bool,
    pub confirm_clear_logs: bool,
    pub new_default_dir: String,
    pub default_dir_msg: Option<(bool, String)>,
    autorun: bool,
}

impl App {
    pub fn new(store: Store, opts: Options) -> App {
        let settings = store.load_settings();
        let mut presets = builtin_presets();
        presets.extend(store.load_presets());
        let logs = store.load_logs();
        let launch = LaunchState::new(&settings);
        App {
            page: opts.page.unwrap_or(Page::Launch),
            pal: Palette::new(settings.theme),
            settings,
            presets,
            logs,
            store,
            launch,
            notice: None,
            applied_theme: None,
            preset_name: String::new(),
            preset_include_command: false,
            confirm_clear_logs: false,
            new_default_dir: String::new(),
            default_dir_msg: None,
            autorun: opts.autorun,
        }
    }

    pub fn notify_info(&mut self, text: &str) {
        self.notice = Some(Notice { kind: NoticeKind::Info, text: text.into(), at: Instant::now() });
    }

    pub fn notify_error(&mut self, text: &str) {
        self.notice = Some(Notice { kind: NoticeKind::Error, text: text.into(), at: Instant::now() });
    }

    pub fn save_settings(&mut self) {
        if let Err(e) = self.store.save_settings(&self.settings) {
            self.notify_error(&format!("Could not save settings: {e}"));
        }
    }

    pub fn save_presets(&mut self) {
        if let Err(e) = self.store.save_presets(&self.presets) {
            self.notify_error(&format!("Could not save presets: {e}"));
        }
    }

    /// Record a finished or rejected run (names only, never values).
    pub fn push_log(&mut self, entry: LogEntry) {
        if !self.settings.logging_enabled {
            return;
        }
        self.logs.insert(0, entry);
        self.logs.truncate(self.settings.max_log_entries);
        if let Err(e) = self.store.save_logs(&self.logs) {
            self.notify_error(&format!("Could not save logs: {e}"));
        }
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        let pal = self.pal;
        egui::SidePanel::left("sidebar")
            .exact_width(236.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(pal.sidebar).inner_margin(Margin::symmetric(12, 18)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    theme::logo(ui, &pal, 40.0);
                    ui.vertical(|ui| {
                        ui.add_space(1.0);
                        ui.label(RichText::new("EnvSandbox").size(21.0).strong().color(egui::Color32::WHITE));
                    });
                });
                ui.label(RichText::new("Linux Environment Sandbox Launcher").size(12.0).color(pal.sidebar_muted));
                ui.add_space(22.0);
                for (page, icon, label) in [
                    (Page::Launch, "▶", "Launch"),
                    (Page::Presets, "☰", "Presets"),
                    (Page::Logs, "📝", "Logs"),
                    (Page::Settings, "⚙", "Settings"),
                    (Page::About, "ℹ", "About"),
                ] {
                    if theme::nav_item(ui, &pal, icon, label, self.page == page) {
                        self.page = page;
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.label(RichText::new("Environment restriction, not\nfull process isolation.").size(11.5).color(pal.sidebar_muted));
                    ui.label(RichText::new(env_sandbox::cli::version_string().replace("env-sandbox", "core")).size(11.5).color(pal.sidebar_muted));
                });
            });
    }

    fn notice_bar(&mut self, ui: &mut egui::Ui) {
        let Some(n) = &self.notice else { return };
        if n.at.elapsed() > Duration::from_secs(8) {
            self.notice = None;
            return;
        }
        let pal = self.pal;
        let (fill, fg, icon) = match n.kind {
            NoticeKind::Info => (pal.soft_primary, pal.primary, "ℹ"),
            NoticeKind::Error => (pal.soft_danger, pal.danger, "⚠"),
        };
        let text = n.text.clone();
        let mut close = false;
        theme::row_frame(fill, fg.linear_multiply(0.5)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon).color(fg).strong());
                ui.label(RichText::new(text).color(pal.text));
                theme::right_aligned(ui, |ui| {
                    if ui.add(theme::small_button("✕")).clicked() {
                        close = true;
                    }
                });
            });
        });
        ui.add_space(6.0);
        if close {
            self.notice = None;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.applied_theme != Some(self.settings.theme) {
            self.pal = Palette::new(self.settings.theme);
            theme::apply(ctx, &self.pal, self.settings.theme);
            self.applied_theme = Some(self.settings.theme);
        }
        if self.autorun {
            self.autorun = false;
            self.run_clicked();
        }
        if let Some(entry) = self.launch.poll() {
            self.push_log(entry);
        }

        self.sidebar(ctx);
        let pal = self.pal;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal.bg).inner_margin(Margin::same(22))).show(ctx, |ui| {
            self.notice_bar(ui);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(1240.0));
                match self.page {
                    Page::Launch => self.launch_page(ui),
                    Page::Presets => self.presets_page(ui),
                    Page::Logs => self.logs_page(ui),
                    Page::Settings => self.settings_page(ui),
                    Page::About => self.about_page(ui),
                }
                ui.add_space(20.0);
            });
        });

        if self.launch.is_running() {
            ctx.request_repaint_after(Duration::from_millis(40));
        } else if self.notice.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}
