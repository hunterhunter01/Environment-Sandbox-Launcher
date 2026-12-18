//! Tests for src/executor.rs: run real child processes through the library.
//! A global lock serialises them: writing a script and exec'ing it while
//! another thread forks can fail with ETXTBSY, a well-known test-only race.

use env_sandbox::environment::{build_environment, EnvMap};
use env_sandbox::error::SandboxError;
use env_sandbox::executor::*;
use env_sandbox::validator::{resolve_command, validate_path_dirs, ResolvedCommand};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use tempfile::tempdir;

static LOCK: Mutex<()> = Mutex::new(());
fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

fn sys_dirs() -> Vec<PathBuf> {
    validate_path_dirs(&["/usr/bin".to_string()]).unwrap()
}

fn resolve(name: &str) -> ResolvedCommand {
    resolve_command(OsStr::new(name), &sys_dirs()).unwrap()
}

fn args(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

fn parent(pairs: &[(&str, &str)]) -> EnvMap {
    pairs.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))).collect()
}

/// Run the command and capture stdout (uses build_command so we can capture).
fn capture(name: &str, a: &[&str], env: &EnvMap) -> (String, i32) {
    let cmd = resolve(name);
    let out = build_command(&cmd, &args(a), env).output().unwrap();
    (String::from_utf8_lossy(&out.stdout).into_owned(), out.status.code().unwrap_or(-1))
}

fn sandbox_env(allow: &[&str], p: &EnvMap) -> EnvMap {
    let allow: Vec<String> = allow.iter().map(|s| s.to_string()).collect();
    build_environment(&allow, &sys_dirs(), p).unwrap()
}

#[test]
fn child_sees_exactly_the_sanitised_environment() {
    let _g = lock();
    let p = parent(&[
        ("HOME", "/home/test"),
        ("LANG", "C"),
        ("SECRET_TOKEN", "hunter2"),
        ("LD_LIBRARY_PATH", "/tmp/evil"),
        ("PYTHONPATH", "/tmp/evil"),
        ("PATH", "/tmp/evil"),
    ]);
    let env = sandbox_env(&["HOME", "LANG"], &p);
    let (out, code) = capture("env", &[], &env);
    assert_eq!(code, 0);
    let lines: BTreeSet<&str> = out.lines().collect();
    let expected: BTreeSet<&str> =
        ["HOME=/home/test", "LANG=C", "PATH=/usr/bin"].into_iter().collect();
    assert_eq!(lines, expected);
}

#[test]
fn real_parent_process_environment_does_not_leak() {
    let _g = lock();
    // The test process itself has an environment (PATH, HOME, CARGO_*, ...).
    let real_parent: EnvMap = std::env::vars_os().collect();
    assert!(real_parent.len() > 2);
    let env = sandbox_env(&[], &real_parent);
    let (out, _) = capture("env", &[], &env);
    assert_eq!(out.trim(), "PATH=/usr/bin");
}

#[test]
fn env_clear_is_effective_even_with_empty_map() {
    let _g = lock();
    let cmd = resolve("env");
    let out = build_command(&cmd, &[], &EnvMap::new()).output().unwrap();
    assert!(out.stdout.is_empty(), "child must have no variables at all");
}

#[test]
fn arguments_are_passed_verbatim_without_shell_interpretation() {
    let _g = lock();
    let nasty = [
        "plain",
        "two words",
        "$(id)",
        "`id`",
        "a;b",
        "a && b",
        "a | b",
        "*",
        "--help",
        "-n",
        "'quoted'",
        "\"dq\"",
        "$HOME",
        "",
        "tab\there",
    ];
    let env = sandbox_env(&[], &EnvMap::new());
    // printf '%s\n' prints each argument on its own line.
    let mut a = vec!["%s\\n"];
    a.extend(nasty);
    let (out, code) = capture("printf", &a, &env);
    assert_eq!(code, 0);
    let got: Vec<&str> = out.split('\n').take(nasty.len()).collect();
    assert_eq!(got, nasty.to_vec());
}

#[test]
fn argv0_is_the_name_the_user_typed() {
    let _g = lock();
    // `sh` is a symlink to dash; $0 inside `sh -c` reports argv[0].
    let env = sandbox_env(&[], &EnvMap::new());
    let (out, _) = capture("sh", &["-c", "echo $0"], &env);
    assert_eq!(out.trim(), "sh");
}

#[test]
fn exit_codes_are_propagated() {
    let _g = lock();
    let env = sandbox_env(&[], &EnvMap::new());
    assert_eq!(run(&resolve("true"), &[], &env).unwrap(), Outcome::Exited(0));
    assert_eq!(run(&resolve("false"), &[], &env).unwrap(), Outcome::Exited(1));
    assert_eq!(
        run(&resolve("sh"), &args(&["-c", "exit 42"]), &env).unwrap(),
        Outcome::Exited(42)
    );
}

#[test]
fn termination_by_signal_is_reported() {
    let _g = lock();
    let env = sandbox_env(&[], &EnvMap::new());
    let o = run(&resolve("sh"), &args(&["-c", "kill -9 $$"]), &env).unwrap();
    assert_eq!(o, Outcome::Signaled(9));
    assert_eq!(o.exit_code(), 137);
    let o = run(&resolve("sh"), &args(&["-c", "kill -TERM $$"]), &env).unwrap();
    assert_eq!(o, Outcome::Signaled(15));
    assert_eq!(o.exit_code(), 143);
}

#[test]
fn outcome_exit_codes() {
    assert_eq!(Outcome::Exited(0).exit_code(), 0);
    assert_eq!(Outcome::Exited(255).exit_code(), 255);
    assert_eq!(Outcome::Signaled(11).exit_code(), 139);
}

#[test]
fn child_lookup_uses_only_the_sandbox_path() {
    let _g = lock();
    // Inside the child, `sh -c 'command -v ls'` must resolve via the approved PATH.
    let env = sandbox_env(&[], &parent(&[("PATH", "/tmp/evil")]));
    let (out, _) = capture("sh", &["-c", "command -v ls"], &env);
    assert_eq!(out.trim(), "/usr/bin/ls");
}

#[test]
fn script_with_missing_interpreter_fails_cleanly() {
    let _g = lock();
    let d = tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let script = d.path().join("broken");
    fs::write(&script, "#!/nonexistent/interpreter\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let dirs = validate_path_dirs(&[d.path().to_str().unwrap().to_string()]).unwrap();
    let cmd = resolve_command(OsStr::new("broken"), &dirs).unwrap();
    let err = run(&cmd, &[], &EnvMap::new()).unwrap_err();
    assert!(matches!(
        err,
        SandboxError::CommandNotFound(_) | SandboxError::Spawn { .. }
    ));
    assert_ne!(err.exit_code(), 0);
}

#[test]
fn file_replaced_after_validation_is_caught_at_exec() {
    // Narrow demonstration of the TOCTOU window: remove the file between
    // resolve and run. The launcher reports an error instead of running anything.
    let _g = lock();
    let d = tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let script = d.path().join("tool");
    fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let dirs = validate_path_dirs(&[d.path().to_str().unwrap().to_string()]).unwrap();
    let cmd = resolve_command(OsStr::new("tool"), &dirs).unwrap();
    fs::remove_file(&script).unwrap();
    assert!(matches!(
        run(&cmd, &[], &EnvMap::new()),
        Err(SandboxError::CommandNotFound(_))
    ));
}
