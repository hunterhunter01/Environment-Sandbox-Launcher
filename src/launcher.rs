//! High-level launch API used by front ends (the GUI).
//!
//! A front end hands over a [`LaunchRequest`] (plain strings). **All** security
//! decisions happen here and in the modules below it; the front end only
//! displays the result. Two steps:
//!
//! 1. [`prepare`] validates everything and records, per check, whether it
//!    *actually ran* and whether it passed ([`Check`]). A front end can only
//!    show a security check as passed if this function returned `Passed`.
//! 2. [`execute`] runs a [`PreparedLaunch`], streams stdout/stderr as
//!    [`OutputEvent`]s while the child runs, supports cancellation, and returns
//!    the real exit status.
//!
//! There is no way to call `execute` without a `PreparedLaunch`, and the only
//! way to obtain one is a successful `prepare`.

use crate::environment::{build_environment, EnvMap};
use crate::error::{Result, SandboxError};
use crate::executor::{build_command, outcome_from_status, Outcome};
use crate::validator::{self, ResolvedCommand};
use std::ffi::OsString;
use std::io::{ErrorKind, Read};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Per-stream capture limit (4 MiB). Excess output is drained and discarded so
/// a chatty child can neither block on a full pipe nor exhaust our memory.
pub const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;

/// After the child ends, wait at most this long for its pipes to close
/// (a background grandchild may keep them open).
const PIPE_GRACE: Duration = Duration::from_millis(500);

/// Everything a front end may configure. Nothing here is trusted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaunchRequest {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub allow: Vec<String>,
    pub path: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    /// The check ran and succeeded.
    Passed,
    /// The check ran and failed.
    Failed,
    /// The check did not run (an earlier check failed, or `prepare` was not called).
    NotRun,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
    pub status: CheckStatus,
    /// Human-readable result: what was verified, or why it failed.
    pub detail: String,
}

pub const CHECK_ALLOWLIST: &str = "Environment allowlist";
pub const CHECK_PATH: &str = "Restricted PATH directories";
pub const CHECK_EXECUTABLE: &str = "Executable validation";

/// A fully validated launch, ready for [`execute`].
#[derive(Debug, Clone)]
pub struct PreparedLaunch {
    pub command: ResolvedCommand,
    pub args: Vec<OsString>,
    pub env: EnvMap,
    pub dirs: Vec<PathBuf>,
}

impl PreparedLaunch {
    /// Names (never values) of the variables the child will receive.
    pub fn variable_names(&self) -> Vec<String> {
        self.env.keys().map(|k| k.to_string_lossy().into_owned()).collect()
    }
}

/// Result of validation: the per-check report plus the launch or the error.
#[derive(Debug)]
pub struct Preparation {
    pub checks: Vec<Check>,
    pub launch: Result<PreparedLaunch>,
}

fn blank_checks() -> Vec<Check> {
    [CHECK_ALLOWLIST, CHECK_PATH, CHECK_EXECUTABLE]
        .into_iter()
        .map(|name| Check { name, status: CheckStatus::NotRun, detail: "not run yet".into() })
        .collect()
}

/// Validate a request against a snapshot of the parent environment.
///
/// Order matters and mirrors the CLI: allowlist, PATH, executable. A failing
/// check stops the sequence; later checks stay `NotRun`.
pub fn prepare(req: &LaunchRequest, parent: &EnvMap) -> Preparation {
    let mut checks = blank_checks();
    let fail = |checks: &mut Vec<Check>, i: usize, e: SandboxError| -> Preparation {
        checks[i].status = CheckStatus::Failed;
        checks[i].detail = e.to_string();
        for c in checks.iter_mut().skip(i + 1) {
            c.detail = "not run: an earlier check failed".into();
        }
        Preparation { checks: checks.clone(), launch: Err(e) }
    };

    // 1. allowlist
    for name in &req.allow {
        if let Err(e) = validator::ensure_allowed_name(name) {
            return fail(&mut checks, 0, e);
        }
    }
    checks[0].status = CheckStatus::Passed;
    checks[0].detail = format!(
        "{} variable name(s) valid; none on the deny list",
        req.allow.len()
    );

    // 2. PATH directories
    let dirs = match validator::validate_path_dirs(&req.path) {
        Ok(d) => d,
        Err(e) => return fail(&mut checks, 1, e),
    };
    checks[1].status = CheckStatus::Passed;
    checks[1].detail = format!(
        "{} director{} verified: {}",
        dirs.len(),
        if dirs.len() == 1 { "y" } else { "ies" },
        dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ")
    );

    // 3. executable (also builds the environment; cannot fail after 1 and 2,
    //    but any error is still reported rather than unwrapped)
    let env = match build_environment(&req.allow, &dirs, parent) {
        Ok(e) => e,
        Err(e) => return fail(&mut checks, 0, e),
    };
    let command = match validator::resolve_command(&req.program, &dirs) {
        Ok(c) => c,
        Err(e) => return fail(&mut checks, 2, e),
    };
    checks[2].status = CheckStatus::Passed;
    checks[2].detail = format!("resolves to {}", command.path.display());

    Preparation {
        checks,
        launch: Ok(PreparedLaunch { command, args: req.args.clone(), env, dirs }),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// Streamed while the child runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputEvent {
    Data(Stream, String),
    /// The stream exceeded the capture limit; the rest was discarded.
    Truncated(Stream),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionResult {
    pub outcome: Outcome,
    /// True when `cancel` was set and the child was killed.
    pub cancelled: bool,
    pub duration: Duration,
    /// Names (never values) of the variables the child received.
    pub variables: Vec<String>,
}

/// Run a prepared launch. Blocks until the child ends; call from a worker
/// thread. `cancel` may be set from any thread to kill the child (SIGKILL; only
/// the direct child is killed, not processes it started).
pub fn execute(
    p: &PreparedLaunch,
    cancel: &AtomicBool,
    tx: &Sender<OutputEvent>,
) -> Result<ExecutionResult> {
    execute_with_limit(p, cancel, tx, MAX_OUTPUT_BYTES)
}

/// Same as [`execute`] with an explicit per-stream capture limit (for tests).
pub fn execute_with_limit(
    p: &PreparedLaunch,
    cancel: &AtomicBool,
    tx: &Sender<OutputEvent>,
    limit: usize,
) -> Result<ExecutionResult> {
    let mut command = build_command(&p.command, &p.args, &p.env);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let start = Instant::now();
    let mut child = command.spawn().map_err(|e| match e.kind() {
        ErrorKind::NotFound => SandboxError::CommandNotFound(p.command.path.display().to_string()),
        _ => SandboxError::Spawn { path: p.command.path.clone(), source: e },
    })?;

    let readers = [
        child.stdout.take().map(|o| spawn_reader(o, Stream::Stdout, tx.clone(), limit)),
        child.stderr.take().map(|o| spawn_reader(o, Stream::Stderr, tx.clone(), limit)),
    ];

    let mut cancelled = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(e) => {
                return Err(SandboxError::Io { context: "waiting for child".into(), source: e })
            }
        }
        if cancel.load(Ordering::SeqCst) && !cancelled {
            let _ = child.kill();
            cancelled = true;
        }
        thread::sleep(Duration::from_millis(10));
    };

    // Let the readers finish; give up after a short grace period if a
    // background grandchild keeps the pipes open.
    let deadline = Instant::now() + PIPE_GRACE;
    for handle in readers.into_iter().flatten() {
        while !handle.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        if handle.is_finished() {
            let _ = handle.join();
        }
    }

    Ok(ExecutionResult {
        outcome: outcome_from_status(status),
        cancelled,
        duration: start.elapsed(),
        variables: p.variable_names(),
    })
}

fn spawn_reader<R: Read + Send + 'static>(
    mut source: R,
    stream: Stream,
    tx: Sender<OutputEvent>,
    limit: usize,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut pending: Vec<u8> = Vec::new();
        let mut total = 0usize;
        let mut truncated = false;
        loop {
            let n = match source.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            if truncated {
                continue; // keep draining so the child never blocks on a full pipe
            }
            let take = n.min(limit.saturating_sub(total));
            total += take;
            pending.extend_from_slice(&buf[..take]);
            let text = drain_utf8(&mut pending, false);
            if !text.is_empty() && tx.send(OutputEvent::Data(stream, text)).is_err() {
                return; // receiver gone
            }
            if take < n {
                truncated = true;
                let _ = tx.send(OutputEvent::Truncated(stream));
            }
        }
        let rest = drain_utf8(&mut pending, true);
        if !rest.is_empty() {
            let _ = tx.send(OutputEvent::Data(stream, rest));
        }
    })
}

/// Convert as much of `pending` as possible to text. A multi-byte character
/// split across two reads stays in `pending` until its remaining bytes arrive
/// (unless `flush` is true). Invalid bytes become U+FFFD.
pub fn drain_utf8(pending: &mut Vec<u8>, flush: bool) -> String {
    let mut out = String::new();
    loop {
        match std::str::from_utf8(pending) {
            Ok(s) => {
                out.push_str(s);
                pending.clear();
                return out;
            }
            Err(e) => {
                let valid = e.valid_up_to();
                out.push_str(std::str::from_utf8(&pending[..valid]).unwrap_or(""));
                match e.error_len() {
                    Some(len) => {
                        out.push('\u{FFFD}');
                        pending.drain(..valid + len);
                    }
                    None => {
                        pending.drain(..valid);
                        if flush {
                            out.push('\u{FFFD}');
                            pending.clear();
                        }
                        return out;
                    }
                }
            }
        }
    }
}
