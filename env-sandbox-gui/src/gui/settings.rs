//! Settings page.

use super::app::App;
use super::theme::*;
use crate::models::Theme;
use eframe::egui::{self, RichText, Ui};
use env_sandbox::validator::validate_path_dir;

impl App {
    pub fn settings_page(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let before = self.settings.clone();
        page_header(ui, &pal, "Settings", "Appearance, defaults, output and logging preferences. Saved automatically.");

        card(ui, &pal, Some(("🎨", "Appearance")), |ui| {
            ui.horizontal(|ui| {
                ui.label("Theme:");
                ui.radio_value(&mut self.settings.theme, Theme::Light, "Light workspace");
                ui.radio_value(&mut self.settings.theme, Theme::Dark, "Dark workspace");
            });
        });
        ui.add_space(6.0);

        card(ui, &pal, Some(("☰", "Default PATH directories")), |ui| {
            ui.label(RichText::new("Used when the Launch form is created or reset. The core still validates them every time.").size(13.0).color(pal.muted));
            let mut submit = false;
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.new_default_dir).hint_text("/usr/bin").desired_width(300.0).font(egui::TextStyle::Monospace));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
                if ui.add(primary_button(&pal, "Add")).clicked() {
                    submit = true;
                }
            });
            if submit {
                let raw = std::mem::take(&mut self.new_default_dir).trim().to_string();
                self.default_dir_msg = Some(if raw.is_empty() {
                    (false, "Enter a directory.".into())
                } else if self.settings.default_dirs.contains(&raw) {
                    (false, format!("{raw} is already in the list."))
                } else {
                    match validate_path_dir(&raw) {
                        Ok(c) => {
                            self.settings.default_dirs.push(raw);
                            (true, format!("Accepted: {}", c.display()))
                        }
                        Err(e) => (false, e.to_string()),
                    }
                });
            }
            if let Some((ok, m)) = &self.default_dir_msg {
                ui.label(RichText::new(m).size(13.0).color(if *ok { pal.success } else { pal.danger }));
            }
            let mut remove = None;
            for (i, d) in self.settings.default_dirs.iter().enumerate() {
                row_frame(pal.card, pal.border).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(d).monospace().color(pal.text));
                        right_aligned(ui, |ui| {
                            if ui.add(small_button("Remove")).clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                });
            }
            if let Some(i) = remove {
                self.settings.default_dirs.remove(i);
            }
        });
        ui.add_space(6.0);

        card(ui, &pal, Some(("🖵", "Output display")), |ui| {
            ui.checkbox(&mut self.settings.wrap_output, "Wrap long lines");
            ui.checkbox(&mut self.settings.clear_on_run, "Clear the output before each run");
            ui.checkbox(&mut self.settings.auto_scroll, "Scroll to the newest output automatically");
            ui.horizontal(|ui| {
                ui.label("Font size:");
                ui.add(egui::Slider::new(&mut self.settings.font_size, 10.0..=20.0).suffix(" pt"));
            });
        });
        ui.add_space(6.0);

        card(ui, &pal, Some(("📝", "Logging")), |ui| {
            ui.checkbox(&mut self.settings.logging_enabled, "Record executions in the log");
            ui.checkbox(&mut self.settings.log_arguments, "Include command arguments in log entries");
            ui.label(RichText::new("Arguments can contain secrets. Turn this off to log only the program name. Environment values are never logged.").size(12.5).color(pal.muted));
            ui.horizontal(|ui| {
                ui.label("Keep at most:");
                ui.add(egui::Slider::new(&mut self.settings.max_log_entries, 10..=2000).suffix(" entries"));
            });
            let location = self.store.dir().map(|d| d.display().to_string()).unwrap_or_else(|| "not available (settings are kept in memory only)".into());
            ui.label(RichText::new(format!("Stored in: {location}")).monospace().size(12.0).color(pal.muted));
        });

        if self.settings != before {
            self.save_settings();
        }
    }
}
