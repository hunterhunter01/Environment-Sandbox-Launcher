//! Command-line parsing, hand-written on purpose.
//!
//! The grammar is tiny, and a 60-line parser built on `std` keeps the
//! dependency tree empty and every accepted form auditable:
//!
//! ```text
//! env-sandbox [--allow A,B] --path D1,D2 [--risk-report] -- COMMAND [ARGS...]
//! ```
//!
//! Everything after the first `--` belongs to the command and is never
//! interpreted, so arguments such as `--help` reach the child untouched
//! (no argument injection into the launcher itself).

use crate::environment::parse_list;
use crate::error::{Result, SandboxError};
use std::ffi::OsString;

pub const HELP: &str = "\
env-sandbox: run a command with a sanitized environment and a restricted PATH

USAGE:
    env-sandbox [OPTIONS] -- <COMMAND> [ARGS...]

OPTIONS:
    --allow <NAMES>     Comma-separated variables to copy from the current
                        environment (e.g. HOME,LANG). Everything else is dropped.
                        Dangerous variables (LD_PRELOAD, ...) and PATH are refused.
    --path <DIRS>       Comma-separated absolute directories. PATH is built only
                        from these; commands are looked up only in them. Required.
    --risk-report       Print a risk score for the CURRENT environment and exit.
    -h, --help          Print this help.
    -V, --version       Print version.

Options may be repeated, and --opt=value is accepted. Everything after `--` is
the command and its arguments, passed verbatim (no shell is involved).

EXIT CODES:
    child's own code   command ran (128+N if killed by signal N)
    2                  usage error
    125                sandbox refused to run (validation failure)
    126                command found but not executable
    127                command not found

EXAMPLE:
    env-sandbox --allow HOME,LANG --path /usr/bin,/bin -- printenv
";

pub fn version_string() -> String {
    format!("env-sandbox {}", env!("CARGO_PKG_VERSION"))
}

/// Validated launch parameters (names and paths are still *raw*; the
/// validator and environment modules check them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub allow: Vec<String>,
    pub path: Vec<String>,
    /// `command[0]` is the program, the rest are its arguments.
    pub command: Vec<OsString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Run(Config),
    RiskReport,
    Help,
    Version,
}

fn utf8<'a>(arg: &'a OsString, ctx: &str) -> Result<&'a str> {
    arg.to_str()
        .ok_or_else(|| SandboxError::Usage(format!("{ctx} must be valid UTF-8")))
}

/// Parse arguments (without `argv[0]`).
pub fn parse<I>(args: I) -> Result<Action>
where
    I: IntoIterator<Item = OsString>,
{
    let mut it = args.into_iter();
    let mut allow: Vec<String> = Vec::new();
    let mut path: Vec<String> = Vec::new();
    let mut risk = false;
    let mut command: Vec<OsString> = Vec::new();

    while let Some(arg) = it.next() {
        if arg == "--" {
            command = it.collect();
            break;
        }
        let text = utf8(&arg, "options")?;
        // Split `--name=value` into its parts; plain flags yield `None`.
        let (name, inline) = match text.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (text, None),
        };
        match name {
            "-h" | "--help" => return Ok(Action::Help),
            "-V" | "--version" => return Ok(Action::Version),
            "--risk-report" => {
                if inline.is_some() {
                    return Err(SandboxError::Usage("--risk-report takes no value".into()));
                }
                risk = true;
            }
            "--allow" | "--path" => {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        let next = it.next().ok_or_else(|| {
                            SandboxError::Usage(format!("{name} requires a value"))
                        })?;
                        utf8(&next, name)?.to_string()
                    }
                };
                if name == "--allow" {
                    allow.extend(parse_list(&value, "allow")?);
                } else {
                    path.extend(parse_list(&value, "path")?);
                }
            }
            other if other.starts_with('-') => {
                return Err(SandboxError::Usage(format!(
                    "unknown option {other:?} (see --help)"
                )));
            }
            other => {
                return Err(SandboxError::Usage(format!(
                    "unexpected argument {other:?}; put the command after `--`"
                )));
            }
        }
    }

    if risk {
        return Ok(Action::RiskReport);
    }
    if command.is_empty() {
        return Err(SandboxError::Usage(
            "no command given; usage: env-sandbox --path DIRS -- COMMAND [ARGS...]".into(),
        ));
    }
    if path.is_empty() {
        return Err(SandboxError::NoPathDirectories);
    }
    Ok(Action::Run(Config { allow, path, command }))
}
