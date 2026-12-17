//! Validation: variable names, deny list, approved directories, executables.
//!
//! Everything here is a *pure check* that returns a typed error; nothing is
//! executed. The module answers three questions:
//!
//! 1. Is this a legal, non-dangerous environment variable name?
//! 2. Is this directory acceptable as a PATH entry?
//! 3. Which file will a command name resolve to, and is that file trustworthy?

use crate::error::{Result, SandboxError};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// Linux limits a single environment string to 128 KiB; names this long are
/// never legitimate, so we cap far below that.
pub const MAX_ENV_NAME_LEN: usize = 255;

// ---------------------------------------------------------------------------
// Environment variable names
// ---------------------------------------------------------------------------

/// Check the POSIX portable syntax: `[A-Za-z_][A-Za-z0-9_]*`.
///
/// Rejecting `=`, whitespace, NUL, and non-ASCII characters matters because a
/// name like `FOO=bar` would be serialised as `FOO=bar=value` in `envp` and
/// could smuggle a second variable.
pub fn validate_env_name(name: &str) -> Result<()> {
    let bad = |reason| SandboxError::InvalidEnvName {
        name: name.to_string(),
        reason,
    };
    if name.is_empty() {
        return Err(bad("name is empty"));
    }
    if name.len() > MAX_ENV_NAME_LEN {
        return Err(bad("name is too long"));
    }
    let mut chars = name.chars();
    let first = chars.next().expect("non-empty checked above");
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err(bad("must start with a letter or underscore"));
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(bad("only A-Z, a-z, 0-9 and '_' are allowed"));
    }
    Ok(())
}

/// How harmful a variable is if an attacker controls it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Changes behaviour or leaks information, rarely code execution.
    Medium,
    /// Lets an attacker redirect code loading or inject code into a tool.
    High,
    /// Direct code injection into almost any dynamically linked program.
    Critical,
}

impl Severity {
    /// Points contributed to the risk score (see `risk.rs`).
    pub fn weight(self) -> u32 {
        match self {
            Severity::Medium => 8,
            Severity::High => 20,
            Severity::Critical => 40,
        }
    }
}

/// Return the severity if `name` is on the deny list, otherwise `None`.
///
/// The list combines exact names and prefixes:
/// * the glibc dynamic linker (`LD_*`) and its macOS cousin (`DYLD_*`),
/// * shell start-up hooks (`BASH_ENV`, `ENV`, exported functions `BASH_FUNC_*`),
/// * module/library search paths of common interpreters,
/// * locale/terminfo/gconv paths that make libc load attacker-chosen files.
pub fn danger_severity(name: &str) -> Option<Severity> {
    use Severity::*;
    const CRITICAL: &[&str] = &[
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "LD_AUDIT",
        "GCONV_PATH",
        "BASH_ENV",
    ];
    const HIGH: &[&str] = &[
        "ENV",
        "IFS",
        "SHELLOPTS",
        "BASHOPTS",
        "PS4",
        "PROMPT_COMMAND",
        "CDPATH",
        "GLOBIGNORE",
        "PYTHONPATH",
        "PYTHONHOME",
        "PYTHONSTARTUP",
        "PYTHONINSPECT",
        "PERL5LIB",
        "PERL5OPT",
        "PERLLIB",
        "RUBYLIB",
        "RUBYOPT",
        "NODE_OPTIONS",
        "NODE_PATH",
        "CLASSPATH",
        "JAVA_TOOL_OPTIONS",
        "JDK_JAVA_OPTIONS",
        "_JAVA_OPTIONS",
        "LUA_PATH",
        "LUA_CPATH",
        "GOFLAGS",
        "RUSTC_WRAPPER",
        "PKG_CONFIG_PATH",
    ];
    const MEDIUM: &[&str] = &[
        "LOCPATH",
        "NLSPATH",
        "HOSTALIASES",
        "RES_OPTIONS",
        "TERMINFO",
        "TERMINFO_DIRS",
        "TERMCAP",
        "TMPDIR",
        "MALLOC_CHECK_",
        "MALLOC_PERTURB_",
    ];

    if CRITICAL.contains(&name) || name.starts_with("BASH_FUNC_") {
        return Some(Critical);
    }
    if HIGH.contains(&name) || name.starts_with("LD_") || name.starts_with("DYLD_") {
        return Some(High);
    }
    if MEDIUM.contains(&name) {
        return Some(Medium);
    }
    None
}

/// Full admission check for a name passed to `--allow`.
pub fn ensure_allowed_name(name: &str) -> Result<()> {
    validate_env_name(name)?;
    if name == "PATH" {
        return Err(SandboxError::ReservedVariable(name.to_string()));
    }
    if danger_severity(name).is_some() {
        return Err(SandboxError::DangerousVariable(name.to_string()));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// File-system trust checks
// ---------------------------------------------------------------------------

/// uid of the current process, read without `unsafe` or libc from `/proc/self`.
/// Falls back to `u32::MAX`, which makes only root-owned files trusted.
fn current_uid() -> u32 {
    fs::metadata("/proc/self")
        .map(|m| m.uid())
        .unwrap_or(u32::MAX)
}

/// Files owned by root or by the invoking user are trusted; anyone else could
/// have planted or could modify them.
fn trusted_owner(uid: u32) -> bool {
    uid == 0 || uid == current_uid()
}

/// Reject objects that group/others can write, or that untrusted users own.
/// `allow_sticky` permits world-writable *directories* with the sticky bit
/// (such as `/tmp`) when they only appear as an ancestor.
fn check_not_modifiable(
    path: &Path,
    meta: &fs::Metadata,
    allow_sticky: bool,
) -> Result<()> {
    let mode = meta.mode();
    let sticky_dir = meta.is_dir() && mode & 0o1000 != 0;
    if mode & 0o022 != 0 && !(allow_sticky && sticky_dir) {
        return Err(SandboxError::UnsafePermissions {
            path: path.to_path_buf(),
            reason: format!("writable by group or others (mode {:04o})", mode & 0o7777),
        });
    }
    if !trusted_owner(meta.uid()) {
        return Err(SandboxError::UnsafePermissions {
            path: path.to_path_buf(),
            reason: format!(
                "owned by uid {} (neither root nor the current user)",
                meta.uid()
            ),
        });
    }
    Ok(())
}

/// Every directory above `canonical` must not allow another user to rename or
/// replace the entry below it. Otherwise an attacker could swap a trusted
/// directory for their own after validation.
fn check_ancestors(canonical: &Path) -> Result<()> {
    for ancestor in canonical.ancestors().skip(1) {
        let meta = fs::metadata(ancestor).map_err(|e| SandboxError::Io {
            context: format!("cannot stat {}", ancestor.display()),
            source: e,
        })?;
        check_not_modifiable(ancestor, &meta, true)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// PATH directories
// ---------------------------------------------------------------------------

/// Validate one `--path` entry and return its *canonical* form.
///
/// Rules (each blocks a concrete attack):
/// * must be non-empty and absolute: an empty or relative entry means "current
///   directory", the classic PATH-hijack vector;
/// * must not contain `:`: it would be split into extra PATH entries;
/// * must not contain `..`: path-traversal tricks are refused outright;
/// * must exist and be a directory;
/// * symlinks are resolved with `canonicalize`, and the *resolved* path is what
///   ends up in PATH, so later swaps of the symlink do not change the PATH;
/// * the directory and all ancestors must not be writable by group/others and
///   must be owned by root or the current user.
pub fn validate_path_dir(raw: &str) -> Result<PathBuf> {
    let bad = |reason: &str| SandboxError::InvalidPathEntry {
        path: raw.to_string(),
        reason: reason.to_string(),
    };
    if raw.is_empty() {
        return Err(bad("empty entry would mean the current directory"));
    }
    if raw.contains(':') {
        return Err(bad("contains ':' which is the PATH separator"));
    }
    if raw.contains('\0') {
        return Err(bad("contains a NUL byte"));
    }
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err(bad("relative paths are not allowed"));
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(bad("path traversal ('..') is not allowed"));
    }

    let canonical = fs::canonicalize(path)
        .map_err(|e| bad(&format!("cannot be resolved ({e})")))?;
    if canonical.as_os_str().as_bytes().contains(&b':') {
        return Err(bad("resolved path contains ':'"));
    }
    let meta = fs::metadata(&canonical).map_err(|e| bad(&format!("cannot stat ({e})")))?;
    if !meta.is_dir() {
        return Err(bad("not a directory"));
    }
    check_not_modifiable(&canonical, &meta, false)?;
    check_ancestors(&canonical)?;
    Ok(canonical)
}

/// Validate every entry, canonicalise, and drop duplicates while keeping order
/// (order matters: the first directory wins during command lookup).
pub fn validate_path_dirs(raw: &[String]) -> Result<Vec<PathBuf>> {
    if raw.is_empty() {
        return Err(SandboxError::NoPathDirectories);
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for entry in raw {
        let dir = validate_path_dir(entry)?;
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Command resolution
// ---------------------------------------------------------------------------

/// The file that will actually be executed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCommand {
    /// Canonical absolute path (all symlinks resolved).
    pub path: PathBuf,
    /// Name to present as `argv[0]`, as the user typed it. Multi-call binaries
    /// such as busybox dispatch on this, so we must not replace it with the
    /// canonical target name.
    pub argv0: OsString,
}

/// Look `name` up inside a single approved directory.
///
/// Returns `Ok(None)` when nothing suitable exists there, `Err(NotExecutable)`
/// for a regular file without execute bits, and `Err(UnsafePermissions)` when a
/// candidate exists but could have been tampered with.
fn check_candidate(candidate: &Path) -> Result<Option<PathBuf>> {
    let canonical = match fs::canonicalize(candidate) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(SandboxError::Io {
                context: format!("cannot resolve {}", candidate.display()),
                source: e,
            })
        }
    };
    let meta = fs::metadata(&canonical).map_err(|e| SandboxError::Io {
        context: format!("cannot stat {}", canonical.display()),
        source: e,
    })?;
    if !meta.is_file() {
        // A directory (or device) with the same name is skipped, like a shell.
        return Ok(None);
    }
    if meta.mode() & 0o111 == 0 {
        return Err(SandboxError::NotExecutable(canonical));
    }
    // The *resolved* file and its directories must be tamper-resistant, even if
    // a symlink in an approved directory points somewhere else.
    check_not_modifiable(&canonical, &meta, false)?;
    check_ancestors(&canonical)?;
    Ok(Some(canonical))
}

/// Resolve `command` against the approved directories.
///
/// * A bare name (`ls`) is searched in `approved`, in order.
/// * An absolute path (`/usr/bin/ls`) is accepted only when its parent
///   directory, after canonicalisation, is one of `approved`.
/// * Anything else containing `/` (`./x`, `bin/x`) is rejected: it would bypass
///   the directory allow-list.
pub fn resolve_command(command: &OsStr, approved: &[PathBuf]) -> Result<ResolvedCommand> {
    let display = command.to_string_lossy().into_owned();
    if command.is_empty() {
        return Err(SandboxError::CommandNotFound(display));
    }

    if command.as_bytes().contains(&b'/') {
        let path = Path::new(command);
        if !path.is_absolute() {
            return Err(SandboxError::RelativeCommand(display));
        }
        if path.components().any(|c| c == Component::ParentDir) {
            return Err(SandboxError::CommandNotApproved(path.to_path_buf()));
        }
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(SandboxError::CommandNotApproved(path.to_path_buf()));
        };
        let canon_parent = fs::canonicalize(parent)
            .map_err(|_| SandboxError::CommandNotFound(display.clone()))?;
        if !approved.contains(&canon_parent) {
            return Err(SandboxError::CommandNotApproved(path.to_path_buf()));
        }
        return match check_candidate(&canon_parent.join(name))? {
            Some(found) => Ok(ResolvedCommand {
                path: found,
                argv0: name.to_os_string(),
            }),
            None => Err(SandboxError::CommandNotFound(display)),
        };
    }

    let mut first_non_exec: Option<PathBuf> = None;
    for dir in approved {
        match check_candidate(&dir.join(command)) {
            Ok(Some(found)) => {
                return Ok(ResolvedCommand {
                    path: found,
                    argv0: command.to_os_string(),
                })
            }
            Ok(None) => continue,
            Err(SandboxError::NotExecutable(p)) => {
                first_non_exec.get_or_insert(p);
            }
            Err(e) => return Err(e),
        }
    }
    match first_non_exec {
        Some(p) => Err(SandboxError::NotExecutable(p)),
        None => Err(SandboxError::CommandNotFound(display)),
    }
}
