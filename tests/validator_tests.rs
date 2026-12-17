//! Tests for src/validator.rs. All file-system tests use throw-away temp dirs.

use env_sandbox::error::SandboxError;
use env_sandbox::validator::*;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use tempfile::{tempdir, TempDir};

fn mode(path: &Path, m: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(m)).unwrap();
}

fn write_exec(dir: &Path, name: &str, m: u32) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
    mode(&p, m);
    p
}

fn safe_dir() -> TempDir {
    let d = tempdir().unwrap();
    mode(d.path(), 0o755);
    d
}

fn canon(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap()
}

// ---------- environment variable names ----------

#[test]
fn valid_names_are_accepted() {
    for n in ["HOME", "LANG", "_", "_X", "a1", "MY_VAR_2", "lower"] {
        assert!(validate_env_name(n).is_ok(), "{n} should be valid");
    }
}

#[test]
fn invalid_names_are_rejected() {
    let long = "A".repeat(MAX_ENV_NAME_LEN + 1);
    for n in [
        "", "1ABC", "A-B", "A=B", "A B", "HOME\n", "A\0B", "é", "A.B", "$X", "A;B", &long,
    ] {
        assert!(
            matches!(validate_env_name(n), Err(SandboxError::InvalidEnvName { .. })),
            "{n:?} should be invalid"
        );
    }
}

#[test]
fn max_length_name_is_accepted() {
    assert!(validate_env_name(&"A".repeat(MAX_ENV_NAME_LEN)).is_ok());
}

// ---------- deny list ----------

#[test]
fn dangerous_variables_are_rejected_by_allow_check() {
    for n in [
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "LD_AUDIT",
        "LD_DEBUG",
        "LD_ANYTHING_ELSE",
        "DYLD_INSERT_LIBRARIES",
        "PYTHONPATH",
        "PYTHONSTARTUP",
        "PERL5LIB",
        "RUBYOPT",
        "NODE_OPTIONS",
        "BASH_ENV",
        "ENV",
        "IFS",
        "BASH_FUNC_evil",
        "JAVA_TOOL_OPTIONS",
        "GCONV_PATH",
    ] {
        assert!(
            matches!(ensure_allowed_name(n), Err(SandboxError::DangerousVariable(_))),
            "{n} must be rejected"
        );
    }
}

#[test]
fn path_is_reserved() {
    assert!(matches!(
        ensure_allowed_name("PATH"),
        Err(SandboxError::ReservedVariable(_))
    ));
}

#[test]
fn ordinary_variables_pass_the_allow_check() {
    for n in ["HOME", "LANG", "TERM", "USER", "LC_ALL", "TZ"] {
        assert!(ensure_allowed_name(n).is_ok(), "{n} should be allowed");
        assert_eq!(danger_severity(n), None);
    }
}

#[test]
fn severities_are_ordered_and_weighted() {
    assert_eq!(danger_severity("LD_PRELOAD"), Some(Severity::Critical));
    assert_eq!(danger_severity("LD_DEBUG"), Some(Severity::High));
    assert_eq!(danger_severity("PYTHONPATH"), Some(Severity::High));
    assert_eq!(danger_severity("LOCPATH"), Some(Severity::Medium));
    assert!(Severity::Critical.weight() > Severity::High.weight());
    assert!(Severity::High.weight() > Severity::Medium.weight());
}

#[test]
fn deny_list_is_case_sensitive_like_the_kernel() {
    // The dynamic linker only honours the exact upper-case spelling.
    assert_eq!(danger_severity("ld_preload"), None);
}

// ---------- PATH directories ----------

#[test]
fn good_directory_is_accepted_and_canonicalised() {
    let d = safe_dir();
    assert_eq!(validate_path_dir(d.path().to_str().unwrap()).unwrap(), canon(d.path()));
}

#[test]
fn empty_relative_and_dot_entries_are_rejected() {
    for e in ["", ".", "./bin", "bin", "relative/dir", "~/bin"] {
        assert!(
            matches!(validate_path_dir(e), Err(SandboxError::InvalidPathEntry { .. })),
            "{e:?} must be rejected"
        );
    }
}

#[test]
fn traversal_is_rejected() {
    let d = safe_dir();
    let sneaky = format!("{}/../{}", d.path().display(), d.path().file_name().unwrap().to_string_lossy());
    assert!(matches!(
        validate_path_dir(&sneaky),
        Err(SandboxError::InvalidPathEntry { .. })
    ));
}

#[test]
fn colon_in_entry_is_rejected() {
    // Would otherwise be split into two PATH entries.
    assert!(matches!(
        validate_path_dir("/usr/bin:/tmp"),
        Err(SandboxError::InvalidPathEntry { .. })
    ));
}

#[test]
fn directory_whose_real_name_contains_colon_is_rejected() {
    let d = safe_dir();
    let weird = d.path().join("a:b");
    fs::create_dir(&weird).unwrap();
    mode(&weird, 0o755);
    assert!(matches!(
        validate_path_dir(weird.to_str().unwrap()),
        Err(SandboxError::InvalidPathEntry { .. })
    ));
}

#[test]
fn missing_directory_is_rejected() {
    let d = safe_dir();
    let missing = d.path().join("nope");
    assert!(matches!(
        validate_path_dir(missing.to_str().unwrap()),
        Err(SandboxError::InvalidPathEntry { .. })
    ));
}

#[test]
fn regular_file_is_not_a_directory() {
    let d = safe_dir();
    let f = d.path().join("file");
    fs::write(&f, "x").unwrap();
    assert!(matches!(
        validate_path_dir(f.to_str().unwrap()),
        Err(SandboxError::InvalidPathEntry { .. })
    ));
}

#[test]
fn world_and_group_writable_directories_are_rejected() {
    for m in [0o777, 0o757, 0o775, 0o770 | 0o020, 0o722] {
        let d = tempdir().unwrap();
        mode(d.path(), m);
        assert!(
            matches!(
                validate_path_dir(d.path().to_str().unwrap()),
                Err(SandboxError::UnsafePermissions { .. })
            ),
            "mode {m:o} must be rejected"
        );
    }
}

#[test]
fn directory_under_a_writable_parent_is_rejected() {
    // parent is 0777 without sticky bit: anyone could swap `child` out.
    let parent = tempdir().unwrap();
    let child = parent.path().join("child");
    fs::create_dir(&child).unwrap();
    mode(&child, 0o755);
    mode(parent.path(), 0o777);
    assert!(matches!(
        validate_path_dir(child.to_str().unwrap()),
        Err(SandboxError::UnsafePermissions { .. })
    ));
    mode(parent.path(), 0o755); // let TempDir clean up
}

#[test]
fn sticky_world_writable_ancestor_is_tolerated() {
    // /tmp-style parent (1777) is acceptable as an ancestor.
    let parent = tempdir().unwrap();
    let child = parent.path().join("child");
    fs::create_dir(&child).unwrap();
    mode(&child, 0o755);
    mode(parent.path(), 0o1777);
    assert!(validate_path_dir(child.to_str().unwrap()).is_ok());
}

#[test]
fn symlinked_directory_is_resolved_to_its_target() {
    let d = safe_dir();
    let real = d.path().join("real");
    fs::create_dir(&real).unwrap();
    mode(&real, 0o755);
    let link = d.path().join("link");
    symlink(&real, &link).unwrap();
    let got = validate_path_dir(link.to_str().unwrap()).unwrap();
    assert_eq!(got, canon(&real));
    assert_ne!(got, link, "PATH must contain the resolved path, not the link");
}

#[test]
fn symlink_to_unsafe_directory_is_rejected() {
    let d = safe_dir();
    let real = d.path().join("real");
    fs::create_dir(&real).unwrap();
    mode(&real, 0o777);
    let link = d.path().join("link");
    symlink(&real, &link).unwrap();
    assert!(matches!(
        validate_path_dir(link.to_str().unwrap()),
        Err(SandboxError::UnsafePermissions { .. })
    ));
}

#[test]
fn dir_list_is_deduplicated_and_ordered() {
    let a = safe_dir();
    let b = safe_dir();
    let link = a.path().join("alias");
    symlink(b.path(), &link).unwrap();
    let raw = vec![
        b.path().to_str().unwrap().to_string(),
        a.path().to_str().unwrap().to_string(),
        link.to_str().unwrap().to_string(), // resolves to b again
    ];
    let dirs = validate_path_dirs(&raw).unwrap();
    assert_eq!(dirs, vec![canon(b.path()), canon(a.path())]);
}

#[test]
fn empty_dir_list_is_an_error() {
    assert!(matches!(
        validate_path_dirs(&[]),
        Err(SandboxError::NoPathDirectories)
    ));
}

// ---------- command resolution ----------

#[test]
fn bare_name_is_found_in_approved_dir() {
    let d = safe_dir();
    write_exec(d.path(), "tool", 0o755);
    let r = resolve_command(OsStr::new("tool"), &[canon(d.path())]).unwrap();
    assert_eq!(r.path, canon(&d.path().join("tool")));
    assert_eq!(r.argv0, OsStr::new("tool"));
}

#[test]
fn earlier_directory_wins() {
    let a = safe_dir();
    let b = safe_dir();
    write_exec(a.path(), "tool", 0o755);
    write_exec(b.path(), "tool", 0o755);
    let r = resolve_command(OsStr::new("tool"), &[canon(a.path()), canon(b.path())]).unwrap();
    assert!(r.path.starts_with(canon(a.path())));
}

#[test]
fn missing_command_is_not_found() {
    let d = safe_dir();
    assert!(matches!(
        resolve_command(OsStr::new("ghost"), &[canon(d.path())]),
        Err(SandboxError::CommandNotFound(_))
    ));
}

#[test]
fn empty_command_is_not_found() {
    let d = safe_dir();
    assert!(matches!(
        resolve_command(OsStr::new(""), &[canon(d.path())]),
        Err(SandboxError::CommandNotFound(_))
    ));
}

#[test]
fn non_executable_file_is_reported_as_such() {
    let d = safe_dir();
    write_exec(d.path(), "data", 0o644);
    assert!(matches!(
        resolve_command(OsStr::new("data"), &[canon(d.path())]),
        Err(SandboxError::NotExecutable(_))
    ));
}

#[test]
fn non_executable_is_skipped_when_a_later_dir_has_a_real_one() {
    let a = safe_dir();
    let b = safe_dir();
    write_exec(a.path(), "tool", 0o644);
    write_exec(b.path(), "tool", 0o755);
    let r = resolve_command(OsStr::new("tool"), &[canon(a.path()), canon(b.path())]).unwrap();
    assert!(r.path.starts_with(canon(b.path())));
}

#[test]
fn directory_with_command_name_is_skipped() {
    let d = safe_dir();
    fs::create_dir(d.path().join("tool")).unwrap();
    assert!(matches!(
        resolve_command(OsStr::new("tool"), &[canon(d.path())]),
        Err(SandboxError::CommandNotFound(_))
    ));
}

#[test]
fn relative_commands_with_slash_are_rejected() {
    let d = safe_dir();
    let dirs = [canon(d.path())];
    for c in ["./tool", "../tool", "bin/tool", "sub/../tool"] {
        assert!(
            matches!(
                resolve_command(OsStr::new(c), &dirs),
                Err(SandboxError::RelativeCommand(_))
            ),
            "{c} must be rejected"
        );
    }
}

#[test]
fn absolute_command_inside_approved_dir_is_accepted() {
    let d = safe_dir();
    let p = write_exec(d.path(), "tool", 0o755);
    let r = resolve_command(p.as_os_str(), &[canon(d.path())]).unwrap();
    assert_eq!(r.path, canon(&p));
    assert_eq!(r.argv0, OsStr::new("tool"));
}

#[test]
fn absolute_command_outside_approved_dirs_is_rejected() {
    let approved = safe_dir();
    let other = safe_dir();
    let p = write_exec(other.path(), "tool", 0o755);
    assert!(matches!(
        resolve_command(p.as_os_str(), &[canon(approved.path())]),
        Err(SandboxError::CommandNotApproved(_))
    ));
}

#[test]
fn absolute_command_with_traversal_is_rejected() {
    let approved = safe_dir();
    let other = safe_dir();
    write_exec(other.path(), "tool", 0o755);
    let sneaky = format!(
        "{}/../{}/tool",
        approved.path().display(),
        other.path().file_name().unwrap().to_string_lossy()
    );
    assert!(matches!(
        resolve_command(OsStr::new(&sneaky), &[canon(approved.path())]),
        Err(SandboxError::CommandNotApproved(_))
    ));
}

#[test]
fn absolute_path_through_symlinked_parent_is_judged_by_canonical_parent() {
    let d = safe_dir();
    let real = d.path().join("real");
    fs::create_dir(&real).unwrap();
    mode(&real, 0o755);
    write_exec(&real, "tool", 0o755);
    let link = d.path().join("link");
    symlink(&real, &link).unwrap();
    let via_link = link.join("tool");
    let r = resolve_command(via_link.as_os_str(), &[canon(&real)]).unwrap();
    assert_eq!(r.path, canon(&real.join("tool")));
}

#[test]
fn symlinked_executable_resolves_to_target_but_keeps_argv0() {
    let d = safe_dir();
    let bin = d.path().join("bin");
    let impl_dir = d.path().join("impl");
    fs::create_dir(&bin).unwrap();
    fs::create_dir(&impl_dir).unwrap();
    mode(&bin, 0o755);
    mode(&impl_dir, 0o755);
    write_exec(&impl_dir, "real-tool", 0o755);
    symlink(impl_dir.join("real-tool"), bin.join("alias")).unwrap();
    let r = resolve_command(OsStr::new("alias"), &[canon(&bin)]).unwrap();
    assert_eq!(r.path, canon(&impl_dir.join("real-tool")));
    assert_eq!(r.argv0, OsStr::new("alias"));
}

#[test]
fn symlink_pointing_into_writable_directory_is_rejected() {
    // Attacker-controlled target location: the link is in a safe directory but
    // the file it resolves to lives somewhere anyone can modify.
    let d = safe_dir();
    let bin = d.path().join("bin");
    let evil = d.path().join("evil");
    fs::create_dir(&bin).unwrap();
    fs::create_dir(&evil).unwrap();
    mode(&bin, 0o755);
    write_exec(&evil, "tool", 0o755);
    mode(&evil, 0o777);
    symlink(evil.join("tool"), bin.join("tool")).unwrap();
    let res = resolve_command(OsStr::new("tool"), &[canon(&bin)]);
    mode(&evil, 0o755);
    assert!(matches!(res, Err(SandboxError::UnsafePermissions { .. })));
}

#[test]
fn group_or_world_writable_executable_is_rejected() {
    for m in [0o775, 0o757, 0o777] {
        let d = safe_dir();
        write_exec(d.path(), "tool", m);
        assert!(
            matches!(
                resolve_command(OsStr::new("tool"), &[canon(d.path())]),
                Err(SandboxError::UnsafePermissions { .. })
            ),
            "mode {m:o} must be rejected"
        );
    }
}

#[test]
fn dangling_symlink_is_not_found() {
    let d = safe_dir();
    symlink(d.path().join("missing-target"), d.path().join("tool")).unwrap();
    assert!(matches!(
        resolve_command(OsStr::new("tool"), &[canon(d.path())]),
        Err(SandboxError::CommandNotFound(_))
    ));
}

#[test]
fn executable_owned_by_another_user_is_rejected_when_running_as_root() {
    let d = safe_dir();
    let p = write_exec(d.path(), "tool", 0o755);
    let me = fs::metadata("/proc/self").unwrap().uid();
    if me != 0 {
        eprintln!("skipped: needs root to chown");
        return;
    }
    std::os::unix::fs::chown(&p, Some(4242), None).unwrap();
    assert!(matches!(
        resolve_command(OsStr::new("tool"), &[canon(d.path())]),
        Err(SandboxError::UnsafePermissions { .. })
    ));
}
