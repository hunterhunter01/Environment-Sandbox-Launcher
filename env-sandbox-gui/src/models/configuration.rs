//! Plain data types shared by the GUI: settings, presets, log entries, and the
//! small helpers around them. No egui types and no security decisions here.

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub theme: Theme,
    /// Starting PATH directories for a new/reset launch form. Still validated
    /// by the core when added and again at launch.
    pub default_dirs: Vec<String>,
    pub wrap_output: bool,
    pub font_size: f32,
    pub clear_on_run: bool,
    pub auto_scroll: bool,
    pub logging_enabled: bool,
    /// When false, logs record only the program, not its arguments.
    pub log_arguments: bool,
    pub max_log_entries: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: Theme::Light,
            default_dirs: vec!["/usr/bin".into(), "/bin".into()],
            wrap_output: true,
            font_size: 13.0,
            clear_on_run: true,
            auto_scroll: true,
            logging_enabled: true,
            log_arguments: true,
            max_log_entries: 500,
        }
    }
}

/// A saved configuration. Loading a preset feeds every entry through the same
/// core checks as typing it by hand, so a preset can never carry a forbidden
/// variable or an unsafe directory into a launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub name: String,
    pub builtin: bool,
    pub allowed: Vec<String>,
    pub dirs: Vec<String>,
    /// Optional command configuration (empty = leave the form's command alone).
    pub program: String,
    pub args: String,
}

pub fn builtin_presets() -> Vec<Preset> {
    let p = |name: &str, allowed: &[&str], dirs: &[&str]| Preset {
        name: name.into(),
        builtin: true,
        allowed: allowed.iter().map(|s| s.to_string()).collect(),
        dirs: dirs.iter().map(|s| s.to_string()).collect(),
        program: String::new(),
        args: String::new(),
    };
    vec![
        p("Minimal Environment", &[], &["/usr/bin", "/bin"]),
        p("Standard Environment", &["HOME", "LANG", "LC_ALL", "TERM", "USER", "TZ"], &["/usr/bin", "/bin"]),
        // Template for building your own: loading it clears the lists.
        p("Custom Environment", &[], &[]),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogStatus {
    Success,
    Failed,
    Rejected,
    Cancelled,
    Signaled,
    Error,
}

impl LogStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            LogStatus::Success => "success",
            LogStatus::Failed => "failed",
            LogStatus::Rejected => "rejected",
            LogStatus::Cancelled => "cancelled",
            LogStatus::Signaled => "signaled",
            LogStatus::Error => "error",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "success" => LogStatus::Success,
            "failed" => LogStatus::Failed,
            "rejected" => LogStatus::Rejected,
            "cancelled" => LogStatus::Cancelled,
            "signaled" => LogStatus::Signaled,
            "error" => LogStatus::Error,
            _ => return None,
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            LogStatus::Success => "Success",
            LogStatus::Failed => "Failed",
            LogStatus::Rejected => "Rejected",
            LogStatus::Cancelled => "Stopped",
            LogStatus::Signaled => "Killed",
            LogStatus::Error => "Error",
        }
    }
}

/// One finished (or rejected) execution. Holds variable *names* only; values
/// are never recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub timestamp: u64,
    pub command: String,
    pub status: LogStatus,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub variables: Vec<String>,
    pub message: String,
}

// ---------------------------------------------------------------------------
// Argument splitting (no shell)
// ---------------------------------------------------------------------------

/// Split a command-line string into words using quote rules only:
/// whitespace separates words, `'...'` is literal, `"..."` allows `\"` and
/// `\\`, and a backslash outside quotes escapes the next character.
///
/// Nothing is expanded: `$VAR`, `$(cmd)`, globs and `~` stay literal text.
/// The words go to the core as separate arguments; no shell is ever involved.
pub fn split_args(input: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' {
                    match chars.peek() {
                        Some(&n) if n == '"' || n == '\\' => {
                            cur.push(n);
                            chars.next();
                        }
                        _ => cur.push('\\'),
                    }
                } else {
                    cur.push(c);
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    in_word = true;
                }
                '\\' => match chars.next() {
                    Some(n) => {
                        cur.push(n);
                        in_word = true;
                    }
                    None => return Err("trailing backslash".into()),
                },
                c if c.is_whitespace() => {
                    if in_word {
                        out.push(std::mem::take(&mut cur));
                        in_word = false;
                    }
                }
                _ => {
                    cur.push(c);
                    in_word = true;
                }
            },
        }
    }
    if quote.is_some() {
        return Err("unterminated quote".into());
    }
    if in_word {
        out.push(cur);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Time (UTC, no external crates)
// ---------------------------------------------------------------------------

pub fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn format_utc(secs: u64) -> String {
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    let rem = secs % 86_400;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn split_plain_and_quoted() {
        assert_eq!(split_args("").unwrap(), w(&[]));
        assert_eq!(split_args("   ").unwrap(), w(&[]));
        assert_eq!(split_args("a b   c").unwrap(), w(&["a", "b", "c"]));
        assert_eq!(split_args("'a b' \"c d\" e").unwrap(), w(&["a b", "c d", "e"]));
        assert_eq!(split_args("a\\ b").unwrap(), w(&["a b"]));
        assert_eq!(split_args("\"say \\\"hi\\\"\"").unwrap(), w(&["say \"hi\""]));
        assert_eq!(split_args("''").unwrap(), w(&[""]));
        assert_eq!(split_args("x\"y z\"w").unwrap(), w(&["xy zw"]));
    }

    #[test]
    fn split_never_expands_anything() {
        assert_eq!(
            split_args("$HOME $(id) `id` ~ * ; && |").unwrap(),
            w(&["$HOME", "$(id)", "`id`", "~", "*", ";", "&&", "|"])
        );
        assert_eq!(split_args("'$(id)'").unwrap(), w(&["$(id)"]));
    }

    #[test]
    fn split_errors() {
        assert!(split_args("'open").is_err());
        assert!(split_args("\"open").is_err());
        assert!(split_args("trailing\\").is_err());
    }

    #[test]
    fn utc_formatting() {
        assert_eq!(format_utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(format_utc(951_782_400), "2000-02-29 00:00:00 UTC");
        assert_eq!(format_utc(1_700_000_000), "2023-11-14 22:13:20 UTC");
    }

    #[test]
    fn builtin_presets_are_the_three_required() {
        let names: Vec<_> = builtin_presets().into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Minimal Environment", "Standard Environment", "Custom Environment"]);
    }

    #[test]
    fn log_status_roundtrip() {
        for s in [LogStatus::Success, LogStatus::Failed, LogStatus::Rejected, LogStatus::Cancelled, LogStatus::Signaled, LogStatus::Error] {
            assert_eq!(LogStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(LogStatus::parse("bogus"), None);
    }
}
