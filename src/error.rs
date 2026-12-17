//! Error type shared by every module.
//!
//! One enum keeps error handling explicit and lets `main` map each failure to a
//! stable process exit code (see [`SandboxError::exit_code`]).

use std::fmt;
use std::io;
use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, SandboxError>;

/// Exit code for command-line usage errors.
pub const EXIT_USAGE: i32 = 2;
/// Exit code for sandbox setup/validation failures (nothing was executed).
pub const EXIT_SANDBOX: i32 = 125;
/// Exit code when the command exists but cannot be executed (shell convention).
pub const EXIT_CANNOT_EXEC: i32 = 126;
/// Exit code when the command was not found (shell convention).
pub const EXIT_NOT_FOUND: i32 = 127;

#[derive(Debug)]
pub enum SandboxError {
    /// Bad command-line usage.
    Usage(String),
    /// Environment variable name is syntactically invalid.
    InvalidEnvName { name: String, reason: &'static str },
    /// Variable is on the deny list (dynamic linker, interpreter hooks, ...).
    DangerousVariable(String),
    /// Variable is managed by the launcher itself (PATH).
    ReservedVariable(String),
    /// A comma-separated list contained an empty item.
    EmptyListItem(&'static str),
    /// A `--path` entry is syntactically unacceptable or unusable.
    InvalidPathEntry { path: String, reason: String },
    /// A file or directory has permissions/ownership we do not trust.
    UnsafePermissions { path: PathBuf, reason: String },
    /// No approved directory was supplied.
    NoPathDirectories,
    /// The command could not be found in any approved directory.
    CommandNotFound(String),
    /// A file with that name exists but is not executable.
    NotExecutable(PathBuf),
    /// Command was given with a directory component that is not approved.
    CommandNotApproved(PathBuf),
    /// Command contains `/` but is not an absolute path.
    RelativeCommand(String),
    /// Spawning the child failed.
    Spawn { path: PathBuf, source: io::Error },
    /// Any other I/O failure, with context.
    Io { context: String, source: io::Error },
}

impl SandboxError {
    /// Process exit code that `main` should use for this error.
    pub fn exit_code(&self) -> i32 {
        match self {
            SandboxError::Usage(_) | SandboxError::EmptyListItem(_) => EXIT_USAGE,
            SandboxError::CommandNotFound(_) => EXIT_NOT_FOUND,
            SandboxError::NotExecutable(_) => EXIT_CANNOT_EXEC,
            SandboxError::Spawn { source, .. } => match source.kind() {
                io::ErrorKind::NotFound => EXIT_NOT_FOUND,
                io::ErrorKind::PermissionDenied => EXIT_CANNOT_EXEC,
                _ => EXIT_SANDBOX,
            },
            _ => EXIT_SANDBOX,
        }
    }
}

impl fmt::Display for SandboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SandboxError::Usage(m) => write!(f, "{m}"),
            SandboxError::InvalidEnvName { name, reason } => {
                write!(f, "invalid environment variable name {name:?}: {reason}")
            }
            SandboxError::DangerousVariable(n) => {
                write!(f, "refusing to allow dangerous variable {n:?}")
            }
            SandboxError::ReservedVariable(n) => write!(
                f,
                "variable {n:?} is managed by the launcher; use --path instead of --allow"
            ),
            SandboxError::EmptyListItem(what) => {
                write!(f, "empty item in --{what} list (check for stray commas)")
            }
            SandboxError::InvalidPathEntry { path, reason } => {
                write!(f, "rejected PATH entry {path:?}: {reason}")
            }
            SandboxError::UnsafePermissions { path, reason } => {
                write!(f, "unsafe permissions on {}: {reason}", path.display())
            }
            SandboxError::NoPathDirectories => {
                write!(f, "no approved directories: at least one --path entry is required")
            }
            SandboxError::CommandNotFound(c) => {
                write!(f, "command {c:?} not found in any approved directory")
            }
            SandboxError::NotExecutable(p) => {
                write!(f, "{} exists but is not executable", p.display())
            }
            SandboxError::CommandNotApproved(p) => write!(
                f,
                "{} is not inside an approved --path directory",
                p.display()
            ),
            SandboxError::RelativeCommand(c) => write!(
                f,
                "command {c:?} contains '/' but is not absolute; use a bare name or an absolute path"
            ),
            SandboxError::Spawn { path, source } => {
                write!(f, "failed to execute {}: {source}", path.display())
            }
            SandboxError::Io { context, source } => write!(f, "{context}: {source}"),
        }
    }
}

impl std::error::Error for SandboxError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SandboxError::Spawn { source, .. } | SandboxError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
