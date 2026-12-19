//! Presets page.

use super::app::{App, Page};
use super::theme::*;
use eframe::egui::{self, RichText, Ui};

const MAX_NAME: usize = 60;

impl App {
    pub fn presets_page(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        page_header(ui, &pal, "Presets", "Save and load allowlist and PATH configurations.");

        card(ui, &pal, Some(("💾", "Save current configuration")), |ui| {
            ui.label(
                RichText::new("Presets are only suggestions. Loading one re-checks every entry with the core, so a preset can never override a security restriction.")
                    .size(13.0)
                    .color(pal.muted),
            );
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.preset_name).hint_text("Preset name").desired_width(260.0));
                ui.checkbox(&mut self.preset_include_command, "Include command and arguments");
                if ui.add(primary_button(&pal, "Save preset")).clicked() {
                    self.save_preset_clicked();
                }
            });
        });
        ui.add_space(6.0);

        let mut load: Option<usize> = None;
        let mut delete: Option<usize> = None;
        for (i, p) in self.presets.iter().enumerate() {
            card(ui, &pal, None, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&p.name).size(16.0).strong().color(pal.text));
                    if p.builtin {
                        badge(ui, "Built-in", pal.primary, pal.soft_primary);
                    }
                    right_aligned(ui, |ui| {
                        if ui.add(primary_button(&pal, "Load")).clicked() {
                            load = Some(i);
                        }
                        if !p.builtin && ui.add(danger_button(&pal, "Delete")).clicked() {
                            delete = Some(i);
                        }
                    });
                });
                let list = |v: &[String]| if v.is_empty() { "none".to_string() } else { v.join(", ") };
                ui.label(RichText::new(format!("Variables: {}", list(&p.allowed))).monospace().size(12.5).color(pal.muted));
                ui.label(RichText::new(format!("Directories: {}", list(&p.dirs))).monospace().size(12.5).color(pal.muted));
                if !p.program.is_empty() {
                    ui.label(RichText::new(format!("Command: {} {}", p.program, p.args)).monospace().size(12.5).color(pal.muted));
                }
            });
            ui.add_space(2.0);
        }

        if let Some(i) = load {
            let p = self.presets[i].clone();
            let refused = self.launch.apply_preset(&p);
            self.page = Page::Launch;
            if refused == 0 {
                self.notify_info(&format!("Loaded preset “{}”.", p.name));
            } else {
                self.notify_error(&format!("Loaded “{}”, but the core refused {refused} entr{}; see the rejected lists.", p.name, if refused == 1 { "y" } else { "ies" }));
            }
        }
        if let Some(i) = delete {
            let name = self.presets.remove(i).name;
            self.save_presets();
            self.notify_info(&format!("Deleted preset “{name}”."));
        }
    }

    fn save_preset_clicked(&mut self) {
        let name = self.preset_name.trim().to_string();
        if name.is_empty() {
            self.notify_error("Enter a name for the preset.");
            return;
        }
        if name.chars().count() > MAX_NAME || name.chars().any(|c| c.is_control()) {
            self.notify_error("Preset names must be at most 60 characters with no control characters.");
            return;
        }
        if self.presets.iter().any(|p| p.builtin && p.name.eq_ignore_ascii_case(&name)) {
            self.notify_error("That name belongs to a built-in preset; choose another.");
            return;
        }
        let preset = self.launch.to_preset(&name, self.preset_include_command);
        match self.presets.iter().position(|p| !p.builtin && p.name == name) {
            Some(i) => self.presets[i] = preset,
            None => self.presets.push(preset),
        }
        self.save_presets();
        self.preset_name.clear();
        self.notify_info(&format!("Saved preset “{name}”."));
    }
}
