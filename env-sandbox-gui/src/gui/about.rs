//! About page.

use super::app::App;
use super::theme::*;
use eframe::egui::{RichText, Ui};

impl App {
    pub fn about_page(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        page_header(ui, &pal, "About", "");
        card(ui, &pal, None, |ui| {
            ui.horizontal(|ui| {
                logo(ui, &pal, 56.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("EnvSandbox").size(26.0).strong().color(pal.text));
                    ui.label(RichText::new("Linux Environment Sandbox Launcher").color(pal.muted));
                    ui.label(RichText::new(format!("GUI version {}  ·  {}", env!("CARGO_PKG_VERSION"), env_sandbox::cli::version_string())).monospace().size(12.5).color(pal.muted));
                });
            });
            ui.add_space(6.0);
            ui.label(RichText::new("Runs a program with a cleared environment, an explicit variable allowlist and a PATH built only from approved directories. The program to run is looked up only in those directories.").color(pal.text));
        });
        ui.add_space(6.0);
        card(ui, &pal, Some(("⚙", "Technology")), |ui| {
            for line in [
                "Rust: the security core (env-sandbox library) uses only the standard library, with no runtime dependencies.",
                "egui / eframe 0.31: this desktop front end.",
                "The GUI contains no security logic. Every check and every execution is performed by the core; the GUI only displays what the core reports.",
            ] {
                ui.label(RichText::new(format!("•  {line}")).color(pal.text));
            }
        });
        ui.add_space(6.0);
        card(ui, &pal, Some(("⚠", "What this does and does not do")), |ui| {
            ui.label(RichText::new("Does: remove inherited environment variables, reject dangerous ones (LD_PRELOAD, PYTHONPATH, …), build PATH from validated directories, and refuse executables that are outside those directories or modifiable by other users.").color(pal.text));
            ui.add_space(4.0);
            ui.label(RichText::new("Does not: isolate the process. There are no namespaces, seccomp filters, resource limits or privilege dropping. The program still runs as you. A small race remains between validating a file and executing it. Stop kills only the started process, not programs it launched.").color(pal.danger));
        });
        ui.add_space(6.0);
        card(ui, &pal, Some(("🎓", "University project")), |ui| {
            ui.label(RichText::new("Environment Sandbox Launcher: a Linux systems-programming and security course project.").color(pal.text));
        });
    }
}
