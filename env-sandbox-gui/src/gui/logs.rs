//! Logs page.

use super::app::App;
use super::theme::*;
use crate::models::{format_utc, LogStatus};
use eframe::egui::{self, RichText, Ui};

impl App {
    pub fn logs_page(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        page_header(ui, &pal, "Logs", "Previous executions. Only variable names are recorded, never their values.");
        card(ui, &pal, None, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} entr{}", self.logs.len(), if self.logs.len() == 1 { "y" } else { "ies" })).strong().color(pal.text));
                if !self.settings.logging_enabled {
                    badge(ui, "Logging is off", pal.warning, pal.soft_warning);
                }
                right_aligned(ui, |ui| {
                    if self.confirm_clear_logs {
                        if ui.add(danger_button(&pal, "Click again to confirm")).clicked() {
                            self.logs.clear();
                            if let Err(e) = self.store.save_logs(&self.logs) {
                                self.notify_error(&format!("Could not save logs: {e}"));
                            } else {
                                self.notify_info("Logs cleared.");
                            }
                            self.confirm_clear_logs = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm_clear_logs = false;
                        }
                    } else if ui.add_enabled(!self.logs.is_empty(), egui::Button::new("🗑  Clear logs").min_size(egui::vec2(0.0, 30.0))).clicked() {
                        self.confirm_clear_logs = true;
                    }
                });
            });
            if self.logs.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("No executions recorded yet. Run a command from the Launch page.").color(pal.muted));
                return;
            }
            ui.add_space(4.0);
            egui::ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("log_grid").striped(true).num_columns(6).spacing([18.0, 9.0]).show(ui, |ui| {
                    for h in ["Time (UTC)", "Command", "Status", "Exit", "Duration", "Variables passed"] {
                        ui.label(RichText::new(h).strong().size(12.0).color(pal.muted));
                    }
                    ui.end_row();
                    for e in &self.logs {
                        ui.label(RichText::new(format_utc(e.timestamp)).monospace().size(12.0).color(pal.text));
                        ui.scope(|ui| {
                            ui.set_max_width(380.0);
                            ui.add(egui::Label::new(RichText::new(&e.command).monospace().size(12.5).color(pal.text)).truncate()).on_hover_text(&e.command);
                        });
                        let (fg, bg) = match e.status {
                            LogStatus::Success => (pal.success, pal.soft_success),
                            LogStatus::Cancelled => (pal.warning, pal.soft_warning),
                            _ => (pal.danger, pal.soft_danger),
                        };
                        ui.scope(|ui| badge(ui, e.status.label(), fg, bg)).response.on_hover_text(&e.message);
                        ui.label(RichText::new(e.exit_code.map(|c| c.to_string()).unwrap_or_else(|| "–".into())).monospace().color(pal.text));
                        ui.label(RichText::new(format!("{} ms", e.duration_ms)).monospace().size(12.0).color(pal.muted));
                        ui.label(RichText::new(if e.variables.is_empty() { "–".to_string() } else { e.variables.join(", ") }).monospace().size(12.0).color(pal.muted));
                        ui.end_row();
                    }
                });
            });
        });
    }
}
