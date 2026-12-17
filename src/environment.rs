//! Construction of the child's environment.
//!
//! The child never sees the parent's environment directly. We take a *snapshot*
//! of the parent (a plain map passed in by the caller), copy over only the
//! variables on the allow-list, and add a `PATH` that is built exclusively from
//! validated directories. Because the snapshot is an argument, this module is
//! deterministic and easy to unit-test without touching the real environment.

use crate::error::{Result, SandboxError};
use crate::validator::ensure_allowed_name;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// Environment as an ordered map (ordered = deterministic output and tests).
pub type EnvMap = BTreeMap<OsString, OsString>;

/// Split a comma-separated CLI value into items, rejecting empty items.
///
/// `what` is only used for the error message ("allow" or "path").
pub fn parse_list(raw: &str, what: &'static str) -> Result<Vec<String>> {
    let items: Vec<String> = raw.split(',').map(|s| s.to_string()).collect();
    if items.iter().any(|s| s.is_empty()) {
        return Err(SandboxError::EmptyListItem(what));
    }
    Ok(items)
}

/// Join validated directories with `:`.
///
/// The directories must already have passed `validate_path_dirs`; this function
/// re-checks the two properties that would corrupt the result if violated
/// (empty list, embedded separator) so it is safe even if misused.
pub fn build_path_value(dirs: &[PathBuf]) -> Result<OsString> {
    if dirs.is_empty() {
        return Err(SandboxError::NoPathDirectories);
    }
    let mut out = OsString::new();
    for (i, d) in dirs.iter().enumerate() {
        if d.as_os_str().is_empty() || d.as_os_str().as_bytes().contains(&b':') {
            return Err(SandboxError::InvalidPathEntry {
                path: d.display().to_string(),
                reason: "empty or contains ':'".to_string(),
            });
        }
        if i > 0 {
            out.push(":");
        }
        out.push(d.as_os_str());
    }
    Ok(out)
}

/// Build the complete environment for the child.
///
/// 1. Validate *every* allow-list name first, so a typo or dangerous entry is
///    an error even when the variable happens not to be set right now.
/// 2. Copy allowed variables that exist in `parent`, byte-for-byte (values are
///    never interpreted, expanded, or re-quoted).
/// 3. Add `PATH` from `approved_dirs`. The parent's PATH is never consulted.
pub fn build_environment(
    allow: &[String],
    approved_dirs: &[PathBuf],
    parent: &EnvMap,
) -> Result<EnvMap> {
    for name in allow {
        ensure_allowed_name(name)?;
    }

    let mut env = EnvMap::new();
    for name in allow {
        if let Some(value) = parent.get(OsStr::new(name)) {
            env.insert(OsString::from(name), value.clone());
        }
    }
    env.insert(OsString::from("PATH"), build_path_value(approved_dirs)?);
    Ok(env)
}
