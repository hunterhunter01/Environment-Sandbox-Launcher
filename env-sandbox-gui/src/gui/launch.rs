//! Launch page. `LaunchState` holds the form and run state and contains no
//! egui code; every verdict (is this name allowed? is this directory safe? did
//! the check pass?) comes from `env_sandbox::validator` / `env_sandbox::launcher`.

use super::app::App;
use super::file_dialog::{DialogMode, FileDialog};
use super::theme::*;
use crate::models::{now_unix, split_args, LogEntry, LogStatus, Preset, Settings};
use crate::runner::Runner;
use eframe::egui::{self, Color32, RichText, Ui};
use env_sandbox::environment::EnvMap;
use env_sandbox::launcher::{
    prepare, Check, CheckStatus, LaunchRequest, OutputEvent, Stream, CHECK_ALLOWLIST, CHECK_EXECUTABLE, CHECK_PATH,
};
use env_sandbox::validator::{danger_severity, ensure_allowed_name, validate_path_dir, Severity};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Variables that are commonly wanted and harmless; shown as one-click chips.
pub const SUGGESTED_VARS: &[&str] = &["HOME", "LANG", "USER", "TERM", "LC_ALL", "TZ"];
/// Variables the UI advertises as blocked. Whether each is *really* blocked is
/// asked of the core (`danger_severity`), not assumed.
pub const SHOWCASE_BLOCKED: &[&str] =
    &["LD_PRELOAD", "LD_LIBRARY_PATH", "LD_AUDIT", "PYTHONPATH", "BASH_ENV", "NODE_OPTIONS"];

const VIEW_LIMIT: usize = 200_000;

pub fn parent_env() -> EnvMap {
    std::env::vars_os().collect()
}

// ---------------------------------------------------------------------------
// Terminal buffer
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Stdout,
    Stderr,
    Info,
    Success,
    Error,
}

#[derive(Default)]
pub struct Terminal {
    pub segments: Vec<(Kind, String)>,
    chars: usize,
    pub trimmed: bool,
}

fn sanitize(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            '\n' | '\t' => Some(c),
            '\r' => None,
            '\u{1b}' => Some('␛'),
            c if c.is_control() => Some('·'),
            c => Some(c),
        })
        .collect()
}

impl Terminal {
    pub fn push(&mut self, kind: Kind, text: &str) {
        let text = sanitize(text);
        if text.is_empty() {
            return;
        }
        self.chars += text.chars().count();
        match self.segments.last_mut() {
            Some((k, s)) if *k == kind => s.push_str(&text),
            _ => self.segments.push((kind, text)),
        }
        // Keep the view bounded; the core already caps what it captures.
        while self.chars > VIEW_LIMIT && self.segments.len() > 1 {
            let (_, s) = self.segments.remove(0);
            self.chars -= s.chars().count();
            self.trimmed = true;
        }
    }

    pub fn clear(&mut self) {
        *self = Terminal::default();
    }

    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    pub fn plain(&self) -> String {
        self.segments.iter().map(|(_, s)| s.as_str()).collect()
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunStatus {
    Idle,
    Running,
    Success,
    Failed(i32),
    Signaled(i32),
    Cancelled,
    Rejected,
    Error,
}

impl RunStatus {
    pub fn label(self) -> String {
        match self {
            RunStatus::Idle => "Idle".into(),
            RunStatus::Running => "Running".into(),
            RunStatus::Success => "Success".into(),
            RunStatus::Failed(c) => format!("Failed (exit {c})"),
            RunStatus::Signaled(s) => format!("Killed (signal {s})"),
            RunStatus::Cancelled => "Stopped".into(),
            RunStatus::Rejected => "Rejected by sandbox".into(),
            RunStatus::Error => "Error".into(),
        }
    }
}

pub struct Validation {
    key: String,
    pub checks: Vec<Check>,
    pub dir_status: Vec<Result<PathBuf, String>>,
    pub args_error: Option<String>,
}

pub struct LastRun {
    pub variables: Vec<String>,
}

struct PendingLog {
    command: String,
    variables: Vec<String>,
}

pub struct LaunchState {
    pub program: String,
    pub args: String,
    pub allowed: Vec<String>,
    pub rejected_vars: Vec<(String, String)>,
    pub dirs: Vec<String>,
    pub rejected_dirs: Vec<(String, String)>,
    pub new_var: String,
    pub new_dir: String,
    pub var_msg: Option<(bool, String)>,
    pub dir_msg: Option<(bool, String)>,
    pub validation: Option<Validation>,
    pub term: Terminal,
    pub status: RunStatus,
    pub detail: String,
    pub last_run: Option<LastRun>,
    pub runner: Option<Runner>,
    pub started: Option<Instant>,
    pub duration: Option<Duration>,
    pub dialog: Option<(FileDialog, DialogTarget)>,
    pending_log: Option<PendingLog>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogTarget {
    Executable,
    Directory,
}

fn blank_checks() -> Vec<Check> {
    [CHECK_ALLOWLIST, CHECK_PATH, CHECK_EXECUTABLE]
        .into_iter()
        .map(|name| Check { name, status: CheckStatus::NotRun, detail: "not validated yet".into() })
        .collect()
}

fn quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

impl LaunchState {
    pub fn new(settings: &Settings) -> LaunchState {
        let mut s = LaunchState {
            program: "/usr/bin/printenv".into(),
            args: String::new(),
            allowed: Vec::new(),
            rejected_vars: Vec::new(),
            dirs: Vec::new(),
            rejected_dirs: Vec::new(),
            new_var: String::new(),
            new_dir: String::new(),
            var_msg: None,
            dir_msg: None,
            validation: None,
            term: Terminal::default(),
            status: RunStatus::Idle,
            detail: "Nothing has been executed yet.".into(),
            last_run: None,
            runner: None,
            started: None,
            duration: None,
            dialog: None,
            pending_log: None,
        };
        s.reset(settings);
        s
    }

    pub fn is_running(&self) -> bool {
        self.runner.is_some()
    }

    /// Back to the starting form: example command, HOME and LANG, default dirs.
    pub fn reset(&mut self, settings: &Settings) {
        self.program = "/usr/bin/printenv".into();
        self.args.clear();
        self.allowed.clear();
        self.rejected_vars.clear();
        self.dirs.clear();
        self.rejected_dirs.clear();
        for v in ["HOME", "LANG"] {
            let _ = self.add_var(v);
        }
        for d in settings.default_dirs.clone() {
            let _ = self.add_dir(&d);
        }
        self.new_var.clear();
        self.new_dir.clear();
        self.var_msg = None;
        self.dir_msg = None;
        self.validation = None;
        self.term.clear();
        self.status = RunStatus::Idle;
        self.detail = "Nothing has been executed yet.".into();
        self.last_run = None;
        self.duration = None;
    }

    // ---- allowlist ----------------------------------------------------

    /// Ask the core whether `name` may be allowed. Accepted names join the
    /// allowlist; refused names are kept (with the core's reason) so the UI
    /// can show them as rejected.
    pub fn add_var(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Enter a variable name.".into());
        }
        if self.allowed.iter().any(|v| v == name) {
            return Err(format!("{name} is already allowed."));
        }
        match ensure_allowed_name(name) {
            Ok(()) => {
                self.rejected_vars.retain(|(n, _)| n != name);
                self.allowed.push(name.to_string());
                Ok(())
            }
            Err(e) => {
                let reason = e.to_string();
                if !self.rejected_vars.iter().any(|(n, _)| n == name) {
                    self.rejected_vars.push((name.to_string(), reason.clone()));
                }
                Err(reason)
            }
        }
    }

    /// Ask the core whether `raw` is an acceptable PATH directory.
    pub fn add_dir(&mut self, raw: &str) -> Result<PathBuf, String> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err("Enter a directory.".into());
        }
        if self.dirs.iter().any(|d| d == raw) {
            return Err(format!("{raw} is already in the list."));
        }
        match validate_path_dir(raw) {
            Ok(canonical) => {
                self.rejected_dirs.retain(|(n, _)| n != raw);
                self.dirs.push(raw.to_string());
                Ok(canonical)
            }
            Err(e) => {
                let reason = e.to_string();
                if !self.rejected_dirs.iter().any(|(n, _)| n == raw) {
                    self.rejected_dirs.push((raw.to_string(), reason.clone()));
                }
                Err(reason)
            }
        }
    }

    /// Load a preset. Every entry goes through `add_var` / `add_dir`, i.e. the
    /// core's checks, so a preset cannot smuggle anything past validation.
    /// Returns how many entries the core refused.
    pub fn apply_preset(&mut self, p: &Preset) -> usize {
        self.allowed.clear();
        self.dirs.clear();
        self.rejected_vars.clear();
        self.rejected_dirs.clear();
        let mut refused = 0;
        for v in &p.allowed {
            if self.add_var(v).is_err() && self.rejected_vars.iter().any(|(n, _)| n == v) {
                refused += 1;
            }
        }
        for d in &p.dirs {
            if self.add_dir(d).is_err() && self.rejected_dirs.iter().any(|(n, _)| n == d) {
                refused += 1;
            }
        }
        if !p.program.is_empty() {
            self.program = p.program.clone();
            self.args = p.args.clone();
        }
        self.validation = None;
        refused
    }

    pub fn to_preset(&self, name: &str, include_command: bool) -> Preset {
        Preset {
            name: name.trim().to_string(),
            builtin: false,
            allowed: self.allowed.clone(),
            dirs: self.dirs.clone(),
            program: if include_command { self.program.clone() } else { String::new() },
            args: if include_command { self.args.clone() } else { String::new() },
        }
    }

    // ---- validation ---------------------------------------------------

    pub fn request(&self) -> Result<LaunchRequest, String> {
        let args = split_args(&self.args)?;
        Ok(LaunchRequest {
            program: self.program.trim().into(),
            args: args.into_iter().map(Into::into).collect(),
            allow: self.allowed.clone(),
            path: self.dirs.clone(),
        })
    }

    fn form_key(&self) -> String {
        format!("{:?}", (&self.program, &self.args, &self.allowed, &self.dirs))
    }

    fn dir_status(&self) -> Vec<Result<PathBuf, String>> {
        self.dirs.iter().map(|d| validate_path_dir(d).map_err(|e| e.to_string())).collect()
    }

    /// Re-run the core's validation if (and only if) the form changed.
    pub fn refresh_validation(&mut self) {
        let key = self.form_key();
        if self.validation.as_ref().is_some_and(|v| v.key == key) {
            return;
        }
        let dir_status = self.dir_status();
        self.validation = Some(match self.request() {
            Err(msg) => Validation { key, checks: blank_checks(), dir_status, args_error: Some(msg) },
            Ok(req) => {
                let prep = prepare(&req, &parent_env());
                Validation { key, checks: prep.checks, dir_status, args_error: None }
            }
        });
    }

    pub fn check(&self, name: &str) -> Option<&Check> {
        self.validation.as_ref()?.checks.iter().find(|c| c.name == name)
    }

    // ---- execution ----------------------------------------------------

    /// Validate with the core and start the run. Returns a log entry when the
    /// core rejected the launch (nothing was executed).
    pub fn start_run(&mut self, settings: &Settings) -> Option<LogEntry> {
        if self.is_running() {
            return None;
        }
        let req = match self.request() {
            Ok(r) => r,
            Err(m) => {
                if settings.clear_on_run {
                    self.term.clear();
                }
                self.term.push(Kind::Error, &format!("Cannot parse the arguments: {m}\nNothing was executed.\n"));
                self.status = RunStatus::Rejected;
                self.detail = "Invalid arguments".into();
                self.validation = None;
                return None;
            }
        };
        if settings.clear_on_run {
            self.term.clear();
        }
        let prep = prepare(&req, &parent_env());
        self.validation = Some(Validation {
            key: self.form_key(),
            checks: prep.checks.clone(),
            dir_status: self.dir_status(),
            args_error: None,
        });
        self.last_run = None;
        let shown_args = req.args.iter().map(|a| quote(&a.to_string_lossy())).collect::<Vec<_>>().join(" ");
        let command_text = |program: &str| {
            if settings.log_arguments || shown_args.is_empty() {
                format!("{program} {shown_args}").trim().to_string()
            } else {
                format!("{program} (arguments hidden)")
            }
        };
        match prep.launch {
            Err(e) => {
                self.term.push(Kind::Error, &format!("Rejected by the sandbox: {e}\nNothing was executed.\n"));
                self.status = RunStatus::Rejected;
                self.detail = "Validation failed; nothing was executed.".into();
                self.duration = None;
                Some(LogEntry {
                    timestamp: now_unix(),
                    command: command_text(&req.program.to_string_lossy()),
                    status: LogStatus::Rejected,
                    exit_code: None,
                    duration_ms: 0,
                    variables: Vec::new(),
                    message: e.to_string(),
                })
            }
            Ok(p) => {
                self.term.push(Kind::Info, &format!("$ {} {}\n", quote(&p.command.path.to_string_lossy()), shown_args).replace(" \n", "\n"));
                self.pending_log = Some(PendingLog {
                    command: command_text(&p.command.path.to_string_lossy()),
                    variables: p.variable_names(),
                });
                self.runner = Some(Runner::start(p));
                self.started = Some(Instant::now());
                self.duration = None;
                self.status = RunStatus::Running;
                self.detail = "Running…".into();
                None
            }
        }
    }

    pub fn stop(&mut self) {
        if let Some(r) = &self.runner {
            r.stop();
            self.detail = "Stopping…".into();
        }
    }

    /// Pull output and the final result from the worker. Returns a log entry
    /// when the run has just finished.
    pub fn poll(&mut self) -> Option<LogEntry> {
        let runner = self.runner.as_mut()?;
        let polled = runner.poll();
        for ev in polled.output {
            match ev {
                OutputEvent::Data(Stream::Stdout, s) => self.term.push(Kind::Stdout, &s),
                OutputEvent::Data(Stream::Stderr, s) => self.term.push(Kind::Stderr, &s),
                OutputEvent::Truncated(_) => {
                    self.term.push(Kind::Info, "\n[output limit reached; the rest was discarded]\n")
                }
            }
        }
        let result = polled.finished?;
        self.runner = None;
        let pending = self.pending_log.take();
        let elapsed = self.started.take().map(|t| t.elapsed()).unwrap_or_default();
        self.duration = Some(elapsed);
        let (status, exit_code, message, variables) = match result {
            Ok(r) => {
                use env_sandbox::executor::Outcome;
                self.duration = Some(r.duration);
                self.last_run = Some(LastRun { variables: r.variables.clone() });
                let (st, code, msg) = if r.cancelled {
                    (RunStatus::Cancelled, None, "Stopped by user.".to_string())
                } else {
                    match r.outcome {
                        Outcome::Exited(0) => (RunStatus::Success, Some(0), "Process finished successfully.".to_string()),
                        Outcome::Exited(c) => (RunStatus::Failed(c), Some(c), format!("Process exited with code {c}.")),
                        Outcome::Signaled(s) => (RunStatus::Signaled(s), None, format!("Process was killed by signal {s}.")),
                    }
                };
                (st, code, msg, r.variables)
            }
            Err(e) => (
                RunStatus::Error,
                None,
                format!("Execution failed: {e}"),
                pending.as_ref().map(|p| p.variables.clone()).unwrap_or_default(),
            ),
        };
        let kind = match status {
            RunStatus::Success => Kind::Success,
            RunStatus::Cancelled => Kind::Info,
            _ => Kind::Error,
        };
        if !self.term.plain().ends_with('\n') && !self.term.is_empty() {
            self.term.push(Kind::Stdout, "\n");
        }
        self.term.push(Kind::Stdout, "\n");
        self.term.push(kind, &format!("{message}\n"));
        self.status = status;
        self.detail = message.clone();
        let log_status = match status {
            RunStatus::Success => LogStatus::Success,
            RunStatus::Failed(_) => LogStatus::Failed,
            RunStatus::Signaled(_) => LogStatus::Signaled,
            RunStatus::Cancelled => LogStatus::Cancelled,
            _ => LogStatus::Error,
        };
        Some(LogEntry {
            timestamp: now_unix(),
            command: pending.map(|p| p.command).unwrap_or_default(),
            status: log_status,
            exit_code,
            duration_ms: self.duration.map(|d| d.as_millis() as u64).unwrap_or(0),
            variables,
            message,
        })
    }
}

// ---------------------------------------------------------------------------
// UI
// ---------------------------------------------------------------------------

fn status_icon(pal: &Palette, s: CheckStatus) -> (&'static str, Color32) {
    match s {
        CheckStatus::Passed => ("✔", pal.success),
        CheckStatus::Failed => ("✖", pal.danger),
        CheckStatus::NotRun => ("○", pal.muted),
    }
}

impl App {
    pub fn launch_page(&mut self, ui: &mut Ui) {
        self.launch.refresh_validation();
        page_header(ui, &self.pal, "Launch", "Run a program with a cleared environment, an allowlist and a restricted PATH.");
        if ui.available_width() > 940.0 {
            ui.columns(2, |cols| {
                self.command_card(&mut cols[0]);
                cols[0].add_space(4.0);
                self.vars_card(&mut cols[0]);
                self.path_card(&mut cols[1]);
                cols[1].add_space(4.0);
                self.security_card(&mut cols[1]);
            });
        } else {
            self.command_card(ui);
            self.vars_card(ui);
            self.path_card(ui);
            self.security_card(ui);
        }
        ui.add_space(4.0);
        self.exec_card(ui);
        self.output_card(ui);
        self.file_dialog_ui(ui.ctx());
    }

    fn command_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        card(ui, &pal, Some(("▶", "Command to Execute")), |ui| {
            field_label(ui, &pal, "Executable path");
            // Buttons first (right-to-left), so the field takes exactly what is left.
            input_row(ui, |ui| {
                if ui.add(small_button("Browse…")).clicked() {
                    let start = std::path::Path::new(self.launch.program.trim()).parent().map(|p| p.to_path_buf());
                    self.launch.dialog = Some((
                        FileDialog::new(start.unwrap_or_else(|| "/usr/bin".into()), DialogMode::File),
                        DialogTarget::Executable,
                    ));
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.launch.program)
                        .hint_text("/usr/bin/printenv")
                        .desired_width(ui.available_width())
                        .font(egui::TextStyle::Monospace),
                );
            });
            field_label(ui, &pal, "Arguments");
            ui.add(
                egui::TextEdit::singleline(&mut self.launch.args)
                    .hint_text("e.g.  HOME   or   -c 'echo hi'   (quotes group words; nothing is expanded)")
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            );
            // Validation feedback: only what the core reported.
            let (icon, color, text) = if let Some(msg) = self.launch.validation.as_ref().and_then(|v| v.args_error.clone()) {
                ("✖", pal.danger, format!("Arguments: {msg}"))
            } else if self.launch.program.trim().is_empty() {
                ("○", pal.muted, "Enter the program to run.".to_string())
            } else if let Some(c) = self.launch.check(CHECK_EXECUTABLE) {
                let (i, col) = status_icon(&pal, c.status);
                (i, col, c.detail.clone())
            } else {
                ("○", pal.muted, "Not validated yet.".to_string())
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(icon).color(color).strong());
                ui.label(RichText::new(text).color(color).size(13.0));
            });
        });
    }

    fn vars_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        card(ui, &pal, Some(("🔑", "Allowed Environment Variables")), |ui| {
            ui.label(RichText::new("Only these are copied from the current environment (if set). Everything else is removed.").size(13.0).color(pal.muted));
            let mut submit = false;
            input_row(ui, |ui| {
                if ui.add(primary_button(&pal, "Add")).clicked() {
                    submit = true;
                }
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.launch.new_var)
                        .hint_text("Variable name, e.g. HOME")
                        .desired_width(ui.available_width())
                        .font(egui::TextStyle::Monospace),
                );
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
            });
            if submit {
                let name = std::mem::take(&mut self.launch.new_var);
                self.launch.var_msg = Some(match self.launch.add_var(&name) {
                    Ok(()) => (true, format!("{} added.", name.trim())),
                    Err(e) => (false, e),
                });
            }
            if let Some((ok, msg)) = &self.launch.var_msg {
                ui.label(RichText::new(msg.clone()).size(13.0).color(if *ok { pal.success } else { pal.danger }));
            }

            let quick: Vec<&&str> = SUGGESTED_VARS.iter().filter(|v| !self.launch.allowed.iter().any(|a| a == **v)).collect();
            if !quick.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Quick add:").size(12.0).color(pal.muted));
                    for v in quick {
                        if ui.add(small_button(&format!("+ {v}"))).clicked() {
                            let _ = self.launch.add_var(v);
                        }
                    }
                });
            }

            ui.add_space(2.0);
            field_label(ui, &pal, &format!("ALLOWED ({})", self.launch.allowed.len()));
            if self.launch.allowed.is_empty() {
                ui.label(RichText::new("None: the child will receive only PATH.").color(pal.muted).size(13.0));
            }
            let mut remove = None;
            for (i, name) in self.launch.allowed.iter().enumerate() {
                row_frame(pal.soft_success, pal.success.linear_multiply(0.35)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("✔").color(pal.success).strong());
                        ui.label(RichText::new(name).monospace().strong().color(pal.text));
                        right_aligned(ui, |ui| {
                            if ui.add(small_button("Remove")).clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                });
            }
            if let Some(i) = remove {
                self.launch.allowed.remove(i);
            }

            if !self.launch.rejected_vars.is_empty() {
                ui.add_space(2.0);
                field_label(ui, &pal, &format!("REJECTED BY THE CORE ({})", self.launch.rejected_vars.len()));
                let mut dismiss = None;
                for (i, (name, reason)) in self.launch.rejected_vars.iter().enumerate() {
                    row_frame(pal.soft_danger, pal.danger.linear_multiply(0.45)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("⛔").color(pal.danger));
                            ui.vertical(|ui| {
                                ui.label(RichText::new(name).monospace().strong().color(pal.danger));
                                ui.label(RichText::new(reason).size(12.0).color(pal.muted));
                            });
                            right_aligned(ui, |ui| {
                                if ui.add(small_button("Dismiss")).clicked() {
                                    dismiss = Some(i);
                                }
                            });
                        });
                    });
                }
                if let Some(i) = dismiss {
                    self.launch.rejected_vars.remove(i);
                }
            }

            ui.add_space(2.0);
            field_label(ui, &pal, "ALWAYS BLOCKED (checked by the core)");
            ui.horizontal_wrapped(|ui| {
                for name in SHOWCASE_BLOCKED {
                    // Plain labels (not framed widgets) so the row wraps at the card edge.
                    let text = match danger_severity(name) {
                        Some(Severity::Critical) => format!("\u{a0}⛔\u{a0}{name}\u{a0}"),
                        Some(_) => format!("\u{a0}⛔\u{a0}{name}\u{a0}"),
                        None => format!(" ? {name} "),
                    };
                    ui.label(RichText::new(text).size(12.0).strong().color(pal.danger).background_color(pal.soft_danger));
                }
            });
        });
    }

    fn path_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        card(ui, &pal, Some(("☰", "Restricted PATH")), |ui| {
            ui.label(RichText::new("PATH is built only from these directories, and commands are looked up only in them. Order matters.").size(13.0).color(pal.muted));
            let mut submit = false;
            input_row(ui, |ui| {
                if ui.add(primary_button(&pal, "Add")).clicked() {
                    submit = true;
                }
                if ui.add(small_button("Browse…")).clicked() {
                    self.launch.dialog = Some((FileDialog::new("/usr".into(), DialogMode::Directory), DialogTarget::Directory));
                }
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.launch.new_dir)
                        .hint_text("/usr/bin")
                        .desired_width(ui.available_width())
                        .font(egui::TextStyle::Monospace),
                );
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
            });
            if submit {
                let raw = std::mem::take(&mut self.launch.new_dir);
                self.launch.dir_msg = Some(match self.launch.add_dir(&raw) {
                    Ok(c) => (true, format!("Accepted: {}", c.display())),
                    Err(e) => (false, e),
                });
            }
            if let Some((ok, msg)) = &self.launch.dir_msg {
                ui.label(RichText::new(msg.clone()).size(13.0).color(if *ok { pal.success } else { pal.danger }));
            }

            ui.add_space(2.0);
            field_label(ui, &pal, &format!("APPROVED DIRECTORIES ({})", self.launch.dirs.len()));
            if self.launch.dirs.is_empty() {
                ui.label(RichText::new("At least one directory is required.").color(pal.danger).size(13.0));
            }
            let mut remove = None;
            let mut swap = None;
            let n = self.launch.dirs.len();
            for (i, dir) in self.launch.dirs.iter().enumerate() {
                let status = self.launch.validation.as_ref().and_then(|v| v.dir_status.get(i));
                let (fill, border, mark, col, note) = match status {
                    Some(Ok(c)) if c.to_string_lossy() == dir.as_str() => {
                        (pal.soft_success, pal.success.linear_multiply(0.35), "✔", pal.success, "verified".to_string())
                    }
                    Some(Ok(c)) => (pal.soft_success, pal.success.linear_multiply(0.35), "✔", pal.success, format!("verified (resolves to {})", c.display())),
                    Some(Err(e)) => (pal.soft_danger, pal.danger.linear_multiply(0.45), "✖", pal.danger, e.clone()),
                    None => (pal.card, pal.border, "○", pal.muted, "not validated yet".to_string()),
                };
                row_frame(fill, border).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(mark).color(col).strong());
                        ui.vertical(|ui| {
                            ui.label(RichText::new(dir).monospace().strong().color(pal.text));
                            ui.label(RichText::new(note).size(12.0).color(if mark == "✖" { pal.danger } else { pal.muted }));
                        });
                        right_aligned(ui, |ui| {
                            if ui.add(small_button("Remove")).clicked() {
                                remove = Some(i);
                            }
                            if i + 1 < n && ui.add(small_button("Down")).clicked() {
                                swap = Some(i);
                            }
                            if i > 0 && ui.add(small_button("Up")).clicked() {
                                swap = Some(i - 1);
                            }
                        });
                    });
                });
            }
            if let Some(i) = remove {
                self.launch.dirs.remove(i);
            } else if let Some(i) = swap {
                self.launch.dirs.swap(i, i + 1);
            }

            if !self.launch.rejected_dirs.is_empty() {
                ui.add_space(2.0);
                field_label(ui, &pal, &format!("REJECTED BY THE CORE ({})", self.launch.rejected_dirs.len()));
                let mut dismiss = None;
                for (i, (name, reason)) in self.launch.rejected_dirs.iter().enumerate() {
                    row_frame(pal.soft_danger, pal.danger.linear_multiply(0.45)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("⛔").color(pal.danger));
                            ui.vertical(|ui| {
                                ui.label(RichText::new(name).monospace().strong().color(pal.danger));
                                ui.label(RichText::new(reason).size(12.0).color(pal.muted));
                            });
                            right_aligned(ui, |ui| {
                                if ui.add(small_button("Dismiss")).clicked() {
                                    dismiss = Some(i);
                                }
                            });
                        });
                    });
                }
                if let Some(i) = dismiss {
                    self.launch.rejected_dirs.remove(i);
                }
            }
        });
    }

    fn security_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        card(ui, &pal, Some(("🛡", "Security Overview")), |ui| {
            ui.label(RichText::new("Each row reports a check the core actually performed. Grey means it has not run.").size(13.0).color(pal.muted));
            let ran = self.launch.last_run.as_ref();
            let allow = self.launch.check(CHECK_ALLOWLIST).cloned();
            let path = self.launch.check(CHECK_PATH).cloned();
            let exec = self.launch.check(CHECK_EXECUTABLE).cloned();
            let rejected = self.launch.rejected_vars.len();
            let rows: Vec<(String, CheckStatus, String)> = vec![
                (
                    "Environment inheritance disabled".into(),
                    if ran.is_some() { CheckStatus::Passed } else { CheckStatus::NotRun },
                    match ran {
                        Some(r) => format!("Applied on the last run: the child received only {} variable(s): {}", r.variables.len(), r.variables.join(", ")),
                        None => "Confirmed when a command runs (env_clear is applied at launch).".into(),
                    },
                ),
                row_from("Allowlist enabled", &allow),
                row_from("Restricted PATH enabled", &path),
                (
                    "Dangerous variables rejected".into(),
                    allow.as_ref().map(|c| c.status).unwrap_or(CheckStatus::NotRun),
                    if rejected > 0 {
                        format!("{rejected} entr{} refused by the core this session; none are on the allowlist.", if rejected == 1 { "y" } else { "ies" })
                    } else {
                        allow.as_ref().map(|c| c.detail.clone()).unwrap_or_else(|| "not validated yet".into())
                    },
                ),
                row_from("Executable validation", &exec),
            ];
            for (name, status, detail) in rows {
                let (icon, color) = status_icon(&pal, status);
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new(icon).color(color).strong().size(15.0));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(name).strong().color(pal.text));
                        ui.label(RichText::new(detail).size(12.0).color(if status == CheckStatus::Failed { pal.danger } else { pal.muted }));
                    });
                });
            }
            ui.add_space(2.0);
            row_frame(pal.soft_warning, pal.warning.linear_multiply(0.5)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("⚠  This restricts the environment and the choice of executable. It is not process isolation: the program still runs as you, with your file, network and process access.")
                        .size(12.5)
                        .color(pal.text),
                );
            });
        });
    }

    fn exec_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        card(ui, &pal, Some(("⚡", "Execution")), |ui| {
            ui.horizontal(|ui| {
                let running = self.launch.is_running();
                if ui.add_enabled(!running, primary_button(&pal, "▶  Run in Sandbox")).clicked() {
                    self.run_clicked();
                }
                if running && ui.add(danger_button(&pal, "■  Stop")).clicked() {
                    self.launch.stop();
                }
                if ui.add_enabled(!running, egui::Button::new("↺  Reset").min_size(egui::vec2(0.0, 32.0))).clicked() {
                    self.launch.reset(&self.settings);
                    self.notify_info("Form reset to defaults.");
                }
                if running {
                    ui.spinner();
                    let secs = self.launch.started.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0);
                    ui.label(RichText::new(format!("Running… {secs:.1}s")).color(pal.muted));
                }
            });
        });
    }

    pub fn run_clicked(&mut self) {
        if let Some(entry) = self.launch.start_run(&self.settings) {
            self.push_log(entry);
        }
    }

    fn output_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        card(ui, &pal, Some(("🖵", "Execution Output")), |ui| {
            ui.horizontal(|ui| {
                let st = self.launch.status;
                let (fg, bg) = match st {
                    RunStatus::Success => (pal.success, pal.soft_success),
                    RunStatus::Running => (pal.primary, pal.soft_primary),
                    RunStatus::Idle => (pal.muted, pal.button),
                    RunStatus::Cancelled => (pal.warning, pal.soft_warning),
                    _ => (pal.danger, pal.soft_danger),
                };
                badge(ui, &st.label(), fg, bg);
                right_aligned(ui, |ui| {
                    if ui.add(small_button("Clear output")).clicked() && !self.launch.is_running() {
                        self.launch.term.clear();
                        if self.launch.status != RunStatus::Idle {
                            self.launch.detail = "Output cleared.".into();
                        }
                    }
                    if ui.add(small_button("Copy")).clicked() {
                        ui.ctx().copy_text(self.launch.term.plain());
                    }
                });
            });
            let term_bg = pal.term_bg;
            let size = self.settings.font_size;
            let wrap = self.settings.wrap_output;
            let stick = self.settings.auto_scroll;
            egui::Frame::new()
                .fill(term_bg)
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::both().id_salt("terminal").max_height(300.0).min_scrolled_height(240.0).auto_shrink([false, false]).stick_to_bottom(stick).show(ui, |ui| {
                        if self.launch.term.is_empty() {
                            ui.label(RichText::new("Output will appear here. Nothing has been executed yet.").monospace().size(size).color(pal.sidebar_muted));
                            return;
                        }
                        let mut job = egui::text::LayoutJob::default();
                        job.wrap.max_width = if wrap { ui.available_width() } else { f32::INFINITY };
                        if self.launch.term.trimmed {
                            job.append("[earlier output not shown]\n", 0.0, tf(size, pal.sidebar_muted));
                        }
                        for (kind, text) in &self.launch.term.segments {
                            let color = match kind {
                                Kind::Stdout => pal.term_text,
                                Kind::Stderr => pal.term_err,
                                Kind::Info => pal.term_info,
                                Kind::Success => pal.term_ok,
                                Kind::Error => pal.term_err,
                            };
                            job.append(text, 0.0, tf(size, color));
                        }
                        ui.add(egui::Label::new(job).selectable(true));
                    });
                });
            let code = match self.launch.status {
                RunStatus::Success => "0".to_string(),
                RunStatus::Failed(c) => c.to_string(),
                RunStatus::Signaled(s) => format!("signal {s}"),
                _ => "–".into(),
            };
            let dur = self.launch.duration.map(|d| format!(" · {} ms", d.as_millis())).unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("Exit code: {code}")).strong().color(pal.text));
                ui.label(RichText::new(format!("· {}{dur}", self.launch.detail)).color(pal.muted));
            });
        });
    }

    fn file_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some((dialog, target)) = self.launch.dialog.as_mut() else { return };
        let target = *target;
        if let Some(choice) = dialog.show(ctx, &self.pal) {
            self.launch.dialog = None;
            if let Some(path) = choice {
                let text = path.to_string_lossy().into_owned();
                match target {
                    DialogTarget::Executable => self.launch.program = text,
                    DialogTarget::Directory => {
                        self.launch.dir_msg = Some(match self.launch.add_dir(&text) {
                            Ok(c) => (true, format!("Accepted: {}", c.display())),
                            Err(e) => (false, e),
                        });
                    }
                }
            }
        }
    }
}

fn row_from(name: &str, check: &Option<Check>) -> (String, CheckStatus, String) {
    match check {
        Some(c) => (name.into(), c.status, c.detail.clone()),
        None => (name.into(), CheckStatus::NotRun, "not validated yet".into()),
    }
}

fn tf(size: f32, color: Color32) -> egui::TextFormat {
    egui::TextFormat { font_id: egui::FontId::monospace(size), color, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn state() -> LaunchState {
        LaunchState::new(&Settings::default())
    }

    fn finish(s: &mut LaunchState) -> LogEntry {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Some(e) = s.poll() {
                return e;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("run did not finish");
    }

    #[test]
    fn defaults_match_the_documented_example() {
        let s = state();
        assert_eq!(s.program, "/usr/bin/printenv");
        assert_eq!(s.allowed, ["HOME", "LANG"]);
        assert_eq!(s.dirs, ["/usr/bin", "/bin"]);
        assert_eq!(s.status, RunStatus::Idle);
    }

    #[test]
    fn dangerous_variables_are_refused_by_the_core_and_listed_as_rejected() {
        let mut s = state();
        for bad in ["LD_PRELOAD", "LD_LIBRARY_PATH", "LD_AUDIT", "PYTHONPATH", "PATH", "A=B", "1X"] {
            assert!(s.add_var(bad).is_err(), "{bad}");
            assert!(!s.allowed.iter().any(|v| v == bad));
            assert!(s.rejected_vars.iter().any(|(n, _)| n == bad), "{bad} listed as rejected");
        }
        assert!(s.add_var("TZ").is_ok());
        assert!(s.add_var("TZ").is_err(), "duplicates refused");
        assert!(s.add_var("  ").is_err());
    }

    #[test]
    fn unsafe_directories_are_refused_by_the_core() {
        let mut s = state();
        for bad in ["/tmp", "relative", "/does/not/exist", "/usr/bin:/tmp", "/usr/../usr/bin", "."] {
            assert!(s.add_dir(bad).is_err(), "{bad}");
            assert!(!s.dirs.iter().any(|d| d == bad));
        }
        assert_eq!(s.rejected_dirs.len(), 6);
        assert!(s.add_dir("/usr/bin").is_err(), "already present");
    }

    #[test]
    fn preset_cannot_override_security_restrictions() {
        let mut s = state();
        let p = Preset {
            name: "evil".into(),
            builtin: false,
            allowed: vec!["HOME".into(), "LD_PRELOAD".into(), "PYTHONPATH".into()],
            dirs: vec!["/usr/bin".into(), "/tmp".into()],
            program: String::new(),
            args: String::new(),
        };
        let refused = s.apply_preset(&p);
        assert_eq!(refused, 3);
        assert_eq!(s.allowed, ["HOME"]);
        assert_eq!(s.dirs, ["/usr/bin"]);
        // and the backend independently rejects even a hand-forced request
        let mut forced = s.request().unwrap();
        forced.allow.push("LD_PRELOAD".into());
        assert!(prepare(&forced, &EnvMap::new()).launch.is_err());
    }

    #[test]
    fn validation_reports_only_what_the_core_checked() {
        let mut s = state();
        s.refresh_validation();
        let v = s.validation.as_ref().unwrap();
        assert!(v.checks.iter().all(|c| c.status == CheckStatus::Passed));
        // break the executable: allowlist/path still pass, executable fails
        s.program = "/etc/passwd".into();
        s.refresh_validation();
        assert_eq!(s.check(CHECK_ALLOWLIST).unwrap().status, CheckStatus::Passed);
        assert_eq!(s.check(CHECK_EXECUTABLE).unwrap().status, CheckStatus::Failed);
        // no directories: path check fails and the executable check does not run
        s.dirs.clear();
        s.refresh_validation();
        assert_eq!(s.check(CHECK_PATH).unwrap().status, CheckStatus::Failed);
        assert_eq!(s.check(CHECK_EXECUTABLE).unwrap().status, CheckStatus::NotRun);
    }

    #[test]
    fn bad_argument_quoting_is_reported_not_executed() {
        let mut s = state();
        s.args = "'unterminated".into();
        s.refresh_validation();
        assert!(s.validation.as_ref().unwrap().args_error.is_some());
        assert!(s.start_run(&Settings::default()).is_none());
        assert_eq!(s.status, RunStatus::Rejected);
        assert!(!s.is_running());
    }

    #[test]
    fn real_run_shows_the_sanitised_environment() {
        let mut s = state();
        std::env::set_var("ENVSANDBOX_GUI_SECRET", "topsecret");
        assert!(s.start_run(&Settings::default()).is_none());
        assert!(s.is_running());
        let log = finish(&mut s);
        let out = s.term.plain();
        assert_eq!(s.status, RunStatus::Success);
        assert!(out.contains("PATH=/usr/bin"), "{out}");
        assert!(!out.contains("ENVSANDBOX_GUI_SECRET") && !out.contains("topsecret"));
        assert!(out.contains("Process finished successfully."));
        assert_eq!(log.status, LogStatus::Success);
        assert_eq!(log.exit_code, Some(0));
        assert!(log.variables.contains(&"PATH".to_string()));
        assert!(!log.message.contains("topsecret"));
        assert_eq!(s.last_run.as_ref().unwrap().variables, log.variables);
    }

    #[test]
    fn rejected_launch_logs_and_executes_nothing() {
        let mut s = state();
        s.program = "/etc/passwd".into();
        let log = s.start_run(&Settings::default()).expect("rejection is logged");
        assert_eq!(log.status, LogStatus::Rejected);
        assert_eq!(s.status, RunStatus::Rejected);
        assert!(s.term.plain().contains("Nothing was executed"));
        assert!(!s.is_running());
    }

    #[test]
    fn failing_command_reports_exit_code_and_stderr() {
        let mut s = state();
        s.program = "sh".into();
        s.args = "-c 'echo oops >&2; exit 7'".into();
        s.start_run(&Settings::default());
        let log = finish(&mut s);
        assert_eq!(s.status, RunStatus::Failed(7));
        assert_eq!(log.status, LogStatus::Failed);
        assert!(s.term.segments.iter().any(|(k, t)| *k == Kind::Stderr && t.contains("oops")));
    }

    #[test]
    fn stop_button_kills_a_running_process() {
        let mut s = state();
        s.program = "sleep".into();
        s.args = "30".into();
        s.start_run(&Settings::default());
        std::thread::sleep(Duration::from_millis(150));
        s.stop();
        let log = finish(&mut s);
        assert_eq!(s.status, RunStatus::Cancelled);
        assert_eq!(log.status, LogStatus::Cancelled);
    }

    #[test]
    fn arguments_can_be_hidden_from_logs() {
        let mut s = state();
        s.program = "echo".into();
        s.args = "super-secret-token".into();
        let settings = Settings { log_arguments: false, ..Settings::default() };
        s.start_run(&settings);
        let log = finish(&mut s);
        assert!(!log.command.contains("super-secret-token"), "{}", log.command);
    }

    #[test]
    fn terminal_sanitises_control_characters_and_is_bounded() {
        let mut t = Terminal::default();
        t.push(Kind::Stdout, "a\u{1b}[31mred\r\n\u{7}");
        assert_eq!(t.plain(), "a␛[31mred\n·");
        let big = "x".repeat(150_000);
        t.push(Kind::Stderr, &big);
        t.push(Kind::Stdout, &big);
        assert!(t.trimmed);
        assert!(t.plain().chars().count() <= VIEW_LIMIT + 150_000);
    }

    #[test]
    fn reset_restores_defaults_and_clears_output() {
        let mut s = state();
        s.add_var("TZ").unwrap();
        s.program = "x".into();
        s.term.push(Kind::Stdout, "hi");
        s.reset(&Settings::default());
        assert_eq!(s.allowed, ["HOME", "LANG"]);
        assert!(s.term.is_empty());
    }
}
