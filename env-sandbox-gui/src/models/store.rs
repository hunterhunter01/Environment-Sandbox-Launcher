//! Persistence for settings, presets and logs in simple tab-separated text
//! files (no serde, no extra dependencies). Files live in
//! `$ENVSANDBOX_CONFIG_DIR`, else `$XDG_CONFIG_HOME/envsandbox`, else
//! `$HOME/.config/envsandbox`. If none is usable the store is in-memory only.
//!
//! Logs contain variable *names* only, never values (see `LogEntry`).

use super::configuration::*;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const LIST_SEP: char = '\u{1f}';

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\t' => o.push_str("\\t"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            LIST_SEP => o.push_str("\\u"),
            c => o.push(c),
        }
    }
    o
}

pub fn unesc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('t') => o.push('\t'),
            Some('n') => o.push('\n'),
            Some('r') => o.push('\r'),
            Some('u') => o.push(LIST_SEP),
            Some('\\') => o.push('\\'),
            Some(other) => {
                o.push('\\');
                o.push(other);
            }
            None => o.push('\\'),
        }
    }
    o
}

fn join_list(items: &[String]) -> String {
    items.iter().map(|s| esc(s)).collect::<Vec<_>>().join(&LIST_SEP.to_string())
}

fn split_list(field: &str) -> Vec<String> {
    if field.is_empty() {
        return Vec::new();
    }
    field.split(LIST_SEP).map(unesc).collect()
}

pub struct Store {
    dir: Option<PathBuf>,
}

impl Store {
    pub fn at(dir: impl Into<PathBuf>) -> Store {
        Store { dir: Some(dir.into()) }
    }

    pub fn in_memory() -> Store {
        Store { dir: None }
    }

    pub fn default_location() -> Store {
        let from_env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let dir = from_env("ENVSANDBOX_CONFIG_DIR")
            .or_else(|| from_env("XDG_CONFIG_HOME").map(|d| d.join("envsandbox")))
            .or_else(|| from_env("HOME").map(|d| d.join(".config").join("envsandbox")));
        Store { dir }
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    fn file(&self, name: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(name))
    }

    fn read_lines(&self, name: &str) -> Vec<String> {
        self.file(name)
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// Write through a temporary file so a crash never leaves a half-written file.
    fn write(&self, name: &str, content: &str) -> io::Result<()> {
        let Some(path) = self.file(name) else { return Ok(()) };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, content)?;
        fs::rename(&tmp, &path)
    }

    // ---- settings ----
    pub fn load_settings(&self) -> Settings {
        let mut s = Settings::default();
        for line in self.read_lines("settings.txt") {
            let Some((k, v)) = line.split_once('\t') else { continue };
            let b = |v: &str| v == "1";
            match k {
                "theme" => s.theme = if v == "dark" { Theme::Dark } else { Theme::Light },
                "default_dirs" => s.default_dirs = split_list(v),
                "wrap_output" => s.wrap_output = b(v),
                "font_size" => {
                    if let Ok(f) = v.parse::<f32>() {
                        s.font_size = f.clamp(9.0, 24.0);
                    }
                }
                "clear_on_run" => s.clear_on_run = b(v),
                "auto_scroll" => s.auto_scroll = b(v),
                "logging_enabled" => s.logging_enabled = b(v),
                "log_arguments" => s.log_arguments = b(v),
                "max_log_entries" => {
                    if let Ok(n) = v.parse::<usize>() {
                        s.max_log_entries = n.clamp(10, 5000);
                    }
                }
                _ => {}
            }
        }
        s
    }

    pub fn save_settings(&self, s: &Settings) -> io::Result<()> {
        let b = |v: bool| if v { "1" } else { "0" };
        let text = format!(
            "theme\t{}\ndefault_dirs\t{}\nwrap_output\t{}\nfont_size\t{}\nclear_on_run\t{}\nauto_scroll\t{}\nlogging_enabled\t{}\nlog_arguments\t{}\nmax_log_entries\t{}\n",
            if s.theme == Theme::Dark { "dark" } else { "light" },
            join_list(&s.default_dirs),
            b(s.wrap_output),
            s.font_size,
            b(s.clear_on_run),
            b(s.auto_scroll),
            b(s.logging_enabled),
            b(s.log_arguments),
            s.max_log_entries
        );
        self.write("settings.txt", &text)
    }

    // ---- presets (custom only; built-ins live in code) ----
    pub fn load_presets(&self) -> Vec<Preset> {
        self.read_lines("presets.txt")
            .iter()
            .filter_map(|line| {
                let f: Vec<&str> = line.split('\t').collect();
                if f.len() != 5 || f[0].is_empty() {
                    return None;
                }
                Some(Preset {
                    name: unesc(f[0]),
                    builtin: false,
                    allowed: split_list(f[1]),
                    dirs: split_list(f[2]),
                    program: unesc(f[3]),
                    args: unesc(f[4]),
                })
            })
            .collect()
    }

    pub fn save_presets(&self, presets: &[Preset]) -> io::Result<()> {
        let text: String = presets
            .iter()
            .filter(|p| !p.builtin)
            .map(|p| format!("{}\t{}\t{}\t{}\t{}\n", esc(&p.name), join_list(&p.allowed), join_list(&p.dirs), esc(&p.program), esc(&p.args)))
            .collect();
        self.write("presets.txt", &text)
    }

    // ---- logs ----
    pub fn load_logs(&self) -> Vec<LogEntry> {
        self.read_lines("logs.txt")
            .iter()
            .filter_map(|line| {
                let f: Vec<&str> = line.split('\t').collect();
                if f.len() != 7 {
                    return None;
                }
                Some(LogEntry {
                    timestamp: f[0].parse().ok()?,
                    status: LogStatus::parse(f[1])?,
                    exit_code: f[2].parse().ok(),
                    duration_ms: f[3].parse().ok()?,
                    command: unesc(f[4]),
                    variables: split_list(f[5]),
                    message: unesc(f[6]),
                })
            })
            .collect()
    }

    pub fn save_logs(&self, logs: &[LogEntry]) -> io::Result<()> {
        let text: String = logs
            .iter()
            .map(|l| {
                format!(
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                    l.timestamp,
                    l.status.as_str(),
                    l.exit_code.map(|c| c.to_string()).unwrap_or_default(),
                    l.duration_ms,
                    esc(&l.command),
                    join_list(&l.variables),
                    esc(&l.message)
                )
            })
            .collect();
        self.write("logs.txt", &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn escaping_roundtrips_awkward_text() {
        for s in ["plain", "tab\there", "nl\nx", "back\\slash", "a\u{1f}b", "\\n literally", "", "ünï €"] {
            assert_eq!(unesc(&esc(s)), s);
            assert!(!esc(s).contains('\t') && !esc(s).contains('\n'));
        }
    }

    #[test]
    fn settings_roundtrip_and_defaults() {
        let d = tempdir().unwrap();
        let st = Store::at(d.path());
        assert_eq!(st.load_settings(), Settings::default(), "missing file gives defaults");
        let s = Settings {
            theme: Theme::Dark,
            default_dirs: vec!["/usr/bin".into(), "/odd\tdir".into()],
            wrap_output: false,
            font_size: 15.0,
            clear_on_run: false,
            auto_scroll: false,
            logging_enabled: false,
            log_arguments: false,
            max_log_entries: 42,
        };
        st.save_settings(&s).unwrap();
        assert_eq!(st.load_settings(), s);
    }

    #[test]
    fn corrupt_settings_fall_back_safely() {
        let d = tempdir().unwrap();
        fs::write(d.path().join("settings.txt"), "font_size\tNaNx\nmax_log_entries\t99999999\ngarbage\nfont_size\t500\n").unwrap();
        let s = Store::at(d.path()).load_settings();
        assert_eq!(s.max_log_entries, 5000);
        assert_eq!(s.font_size, 24.0);
    }

    #[test]
    fn presets_roundtrip_and_builtins_are_not_saved() {
        let d = tempdir().unwrap();
        let st = Store::at(d.path());
        let mut all = builtin_presets();
        all.push(Preset {
            name: "My\ttool".into(),
            builtin: false,
            allowed: vec!["HOME".into(), "LANG".into()],
            dirs: vec!["/usr/bin".into()],
            program: "/usr/bin/env".into(),
            args: "-i 'a b'".into(),
        });
        st.save_presets(&all).unwrap();
        let loaded = st.load_presets();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0], all[3]);
    }

    #[test]
    fn logs_roundtrip_and_hold_names_only() {
        let d = tempdir().unwrap();
        let st = Store::at(d.path());
        let e = LogEntry {
            timestamp: 1_700_000_000,
            command: "/usr/bin/printenv HOME".into(),
            status: LogStatus::Failed,
            exit_code: Some(1),
            duration_ms: 12,
            variables: vec!["HOME".into(), "PATH".into()],
            message: "multi\nline".into(),
        };
        let none = LogEntry { exit_code: None, status: LogStatus::Rejected, ..e.clone() };
        st.save_logs(&[e.clone(), none.clone()]).unwrap();
        assert_eq!(st.load_logs(), vec![e, none]);
        let raw = fs::read_to_string(d.path().join("logs.txt")).unwrap();
        assert!(!raw.contains("/home/"), "no values stored");
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let d = tempdir().unwrap();
        fs::write(d.path().join("logs.txt"), "not\ta\tlog\n\n1\tbogus\t\t1\tc\t\tm\n").unwrap();
        fs::write(d.path().join("presets.txt"), "only\ttwo\n").unwrap();
        let st = Store::at(d.path());
        assert!(st.load_logs().is_empty());
        assert!(st.load_presets().is_empty());
    }

    #[test]
    fn in_memory_store_is_a_harmless_noop() {
        let st = Store::in_memory();
        st.save_settings(&Settings::default()).unwrap();
        assert_eq!(st.load_logs(), vec![]);
        assert!(st.dir().is_none());
    }

    #[test]
    fn save_creates_the_directory() {
        let d = tempdir().unwrap();
        let nested = d.path().join("a/b/c");
        Store::at(&nested).save_logs(&[]).unwrap();
        assert!(nested.join("logs.txt").exists());
    }
}
