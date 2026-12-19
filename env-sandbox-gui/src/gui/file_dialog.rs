//! A small in-app file browser (no extra dependencies, no native dialogs).
//! It only *picks a path*; whether that path is acceptable is the core's call.

use super::theme::*;
use eframe::egui::{self, RichText};
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogMode {
    File,
    Directory,
}

struct Entry {
    name: String,
    is_dir: bool,
}

pub struct FileDialog {
    dir: PathBuf,
    mode: DialogMode,
    entries: Vec<Entry>,
    error: Option<String>,
    selected: Option<PathBuf>,
    path_text: String,
    show_hidden: bool,
}

const MAX_ENTRIES: usize = 5000;

impl FileDialog {
    pub fn new(dir: PathBuf, mode: DialogMode) -> FileDialog {
        let dir = if dir.is_dir() { dir } else { PathBuf::from("/") };
        let mut d = FileDialog { dir, mode, entries: Vec::new(), error: None, selected: None, path_text: String::new(), show_hidden: false };
        d.load();
        d
    }

    fn load(&mut self) {
        self.entries.clear();
        self.error = None;
        self.selected = None;
        self.path_text = self.dir.to_string_lossy().into_owned();
        match fs::read_dir(&self.dir) {
            Err(e) => self.error = Some(format!("Cannot read {}: {e}", self.dir.display())),
            Ok(rd) => {
                for ent in rd.flatten().take(MAX_ENTRIES) {
                    let name = ent.file_name().to_string_lossy().into_owned();
                    if !self.show_hidden && name.starts_with('.') {
                        continue;
                    }
                    // metadata() follows symlinks, so a link to a directory counts as a directory
                    let is_dir = fs::metadata(ent.path()).map(|m| m.is_dir()).unwrap_or(false);
                    if self.mode == DialogMode::Directory && !is_dir {
                        continue;
                    }
                    self.entries.push(Entry { name, is_dir });
                }
                self.entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
            }
        }
    }

    fn go(&mut self, dir: PathBuf) {
        if dir.is_dir() {
            self.dir = dir;
            self.load();
        } else {
            self.error = Some(format!("{} is not a directory", dir.display()));
        }
    }

    /// `None` while open; `Some(None)` when cancelled; `Some(Some(path))` when chosen.
    pub fn show(&mut self, ctx: &egui::Context, pal: &Palette) -> Option<Option<PathBuf>> {
        let mut result: Option<Option<PathBuf>> = None;
        let mut nav: Option<PathBuf> = None;
        let mut reload = false;
        let title = if self.mode == DialogMode::File { "Select an executable" } else { "Select a directory" };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(true)
            .default_size([560.0, 460.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.add(small_button("⬆ Up")).clicked() {
                        if let Some(p) = self.dir.parent() {
                            nav = Some(p.to_path_buf());
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let go = ui.add(small_button("Go")).clicked();
                        let r = ui.add(egui::TextEdit::singleline(&mut self.path_text).desired_width(ui.available_width()).font(egui::TextStyle::Monospace));
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if go || enter {
                            nav = Some(PathBuf::from(self.path_text.trim()));
                        }
                    });
                });
                if ui.checkbox(&mut self.show_hidden, "Show hidden files").changed() {
                    reload = true;
                }
                if let Some(e) = &self.error {
                    ui.label(RichText::new(e).color(pal.danger).size(13.0));
                }
                egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, false]).show(ui, |ui| {
                    for e in &self.entries {
                        let path = self.dir.join(&e.name);
                        let is_sel = self.selected.as_ref() == Some(&path);
                        let label = if e.is_dir { format!("▶  {}/", e.name) } else { format!("      {}", e.name) };
                        if ui.selectable_label(is_sel, label).clicked() {
                            if e.is_dir {
                                nav = Some(path);
                            } else {
                                self.selected = Some(path);
                            }
                        }
                    }
                    if self.entries.is_empty() && self.error.is_none() {
                        ui.label(RichText::new("(empty)").color(pal.muted));
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    match self.mode {
                        DialogMode::File => {
                            let ok = self.selected.is_some();
                            if ui.add_enabled(ok, primary_button(pal, "Select")).clicked() {
                                result = Some(self.selected.clone());
                            }
                            if let Some(p) = &self.selected {
                                ui.label(RichText::new(p.display().to_string()).monospace().size(12.0).color(pal.muted));
                            }
                        }
                        DialogMode::Directory => {
                            if ui.add(primary_button(pal, "Select this folder")).clicked() {
                                result = Some(Some(self.dir.clone()));
                            }
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        result = Some(None);
                    }
                });
            });
        if let Some(p) = nav {
            self.go(p);
        } else if reload {
            self.load();
        }
        result
    }
}
