//! Process execution.
//!
//! Uses `std::process::Command` directly: arguments are passed as separate
//! `argv` entries, so no shell ever parses them and shell injection is
//! impossible by construction. The environment is cleared first and then filled
//! only from the already-built map.

use crate::environment::EnvMap;
use crate::error::{Result, SandboxError};
use crate::validator::ResolvedCommand;
use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::Command;

/// How the child finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Normal exit with this status code.
    Exited(i32),
    /// Killed by this signal number.
    Signaled(i32),
}

impl Outcome {
    /// Exit code the launcher should use: the child's own code, or `128 + n`
    /// for signal `n` (the convention used by POSIX shells).
    pub fn exit_code(self) -> i32 {
        match self {
            Outcome::Exited(c) => c,
            Outcome::Signaled(sig) => 128 + sig,
        }
    }
}

/// Build the `Command` without running it (separated so tests can inspect it).
pub fn build_command(cmd: &ResolvedCommand, args: &[OsString], env: &EnvMap) -> Command {
    let mut c = Command::new(&cmd.path);
    // argv[0] is what the user typed, not the canonical path; multi-call
    // binaries (busybox, coreutils --enable-single-binary) dispatch on it.
    c.arg0(&cmd.argv0);
    c.args(args);
    // env_clear() BEFORE envs(): the child gets exactly `env` and nothing else.
    c.env_clear();
    c.envs(env.iter());
    // stdin/stdout/stderr are inherited (Command's default for `status()`),
    // so output is preserved exactly and nothing is buffered or rewritten.
    c
}

/// Run the command, wait for it, and report how it ended.
pub fn run(cmd: &ResolvedCommand, args: &[OsString], env: &EnvMap) -> Result<Outcome> {
    let mut command = build_command(cmd, args, env);
    let status = command.status().map_err(|e| match e.kind() {
        // The file vanished between validation and exec (TOCTOU window).
        ErrorKind::NotFound => SandboxError::CommandNotFound(cmd.path.display().to_string()),
        _ => SandboxError::Spawn {
            path: cmd.path.clone(),
            source: e,
        },
    })?;
    Ok(outcome_from_status(status))
}

/// Translate an `ExitStatus` into an [`Outcome`].
pub fn outcome_from_status(status: std::process::ExitStatus) -> Outcome {
    if let Some(code) = status.code() {
        Outcome::Exited(code)
    } else if let Some(sig) = status.signal() {
        Outcome::Signaled(sig)
    } else {
        // Stopped/continued states are not reported by `status()`; treat as failure.
        Outcome::Exited(crate::error::EXIT_SANDBOX)
    }
}
