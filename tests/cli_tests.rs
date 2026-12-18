//! CLI parsing tests (library) and end-to-end tests of the compiled binary.

use env_sandbox::cli::*;
use env_sandbox::error::SandboxError;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::process::{Command, Output, Stdio};
use std::io::Write;

fn os(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

fn run_ok(items: &[&str]) -> Config {
    match parse(os(items)).unwrap() {
        Action::Run(c) => c,
        other => panic!("expected Run, got {other:?}"),
    }
}

// ---------- parser ----------

#[test]
fn parses_the_documented_example() {
    let c = run_ok(&["--allow", "HOME,LANG", "--path", "/usr/bin,/bin", "--", "printenv"]);
    assert_eq!(c.allow, vec!["HOME", "LANG"]);
    assert_eq!(c.path, vec!["/usr/bin", "/bin"]);
    assert_eq!(c.command, os(&["printenv"]));
}

#[test]
fn equals_syntax_and_repetition_work() {
    let c = run_ok(&["--allow=HOME", "--allow", "LANG", "--path=/usr/bin", "--path", "/bin", "--", "ls"]);
    assert_eq!(c.allow, vec!["HOME", "LANG"]);
    assert_eq!(c.path, vec!["/usr/bin", "/bin"]);
}

#[test]
fn allow_is_optional() {
    let c = run_ok(&["--path", "/usr/bin", "--", "ls"]);
    assert!(c.allow.is_empty());
}

#[test]
fn everything_after_double_dash_is_the_command_verbatim() {
    let c = run_ok(&["--path", "/usr/bin", "--", "echo", "--allow", "--path", "--help", "--", "-x"]);
    assert_eq!(c.command, os(&["echo", "--allow", "--path", "--help", "--", "-x"]));
}

#[test]
fn help_and_version() {
    assert_eq!(parse(os(&["--help"])).unwrap(), Action::Help);
    assert_eq!(parse(os(&["-h"])).unwrap(), Action::Help);
    assert_eq!(parse(os(&["--version"])).unwrap(), Action::Version);
    assert_eq!(parse(os(&["-V"])).unwrap(), Action::Version);
    assert!(version_string().starts_with("env-sandbox "));
}

#[test]
fn risk_report_needs_no_command_or_path() {
    assert_eq!(parse(os(&["--risk-report"])).unwrap(), Action::RiskReport);
}

#[test]
fn usage_errors() {
    let cases: &[&[&str]] = &[
        &[],                                              // nothing
        &["--path", "/usr/bin"],                          // no command
        &["--path", "/usr/bin", "--"],                    // empty command
        &["--allow", "HOME", "--", "ls"],                 // no --path
        &["--path"],                                      // missing value
        &["--allow"],                                     // missing value
        &["--bogus", "--", "ls"],                         // unknown option
        &["--path", "/usr/bin", "ls"],                    // command without --
        &["--risk-report=1"],                             // flag with value
    ];
    for c in cases {
        assert!(parse(os(c)).is_err(), "{c:?} should fail");
    }
}

#[test]
fn empty_list_items_are_rejected() {
    for c in [
        &["--allow", "A,,B", "--path", "/usr/bin", "--", "ls"][..],
        &["--allow", "", "--path", "/usr/bin", "--", "ls"][..],
        &["--path", "/usr/bin,", "--", "ls"][..],
    ] {
        assert!(matches!(parse(os(c)), Err(SandboxError::EmptyListItem(_))), "{c:?}");
    }
}

#[test]
fn exit_code_mapping() {
    assert_eq!(SandboxError::Usage("x".into()).exit_code(), 2);
    assert_eq!(SandboxError::CommandNotFound("x".into()).exit_code(), 127);
    assert_eq!(SandboxError::NotExecutable("/x".into()).exit_code(), 126);
    assert_eq!(SandboxError::DangerousVariable("x".into()).exit_code(), 125);
}

// ---------- compiled binary ----------

fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_env-sandbox"));
    c.env_clear();
    c
}

fn text(o: &Output) -> (String, String, i32) {
    (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
        o.status.code().unwrap_or(-1),
    )
}

#[test]
fn e2e_environment_is_sanitised() {
    let out = bin()
        .env("HOME", "/home/test")
        .env("LANG", "C")
        .env("SECRET_TOKEN", "hunter2")
        .env("LD_LIBRARY_PATH", "/nonexistent")
        .env("PYTHONPATH", "/nonexistent")
        .env("PATH", "/tmp/evil")
        .args(["--allow", "HOME,LANG", "--path", "/usr/bin,/bin", "--", "env"])
        .output()
        .unwrap();
    let (stdout, _, code) = text(&out);
    assert_eq!(code, 0);
    let lines: BTreeSet<&str> = stdout.lines().collect();
    let expected: BTreeSet<&str> = ["HOME=/home/test", "LANG=C", "PATH=/usr/bin"].into_iter().collect();
    assert_eq!(lines, expected, "/bin is a symlink to /usr/bin and is deduplicated");
}

#[test]
fn e2e_dangerous_allow_is_refused_and_nothing_runs() {
    let out = bin()
        .args(["--allow", "LD_PRELOAD", "--path", "/usr/bin", "--", "echo", "SHOULD-NOT-RUN"])
        .output()
        .unwrap();
    let (stdout, stderr, code) = text(&out);
    assert_eq!(code, 125);
    assert!(stdout.is_empty());
    assert!(stderr.contains("LD_PRELOAD"), "stderr: {stderr}");
}

#[test]
fn e2e_exit_code_and_signal_propagation() {
    let code = |args: &[&str]| {
        let mut full = vec!["--path", "/usr/bin", "--"];
        full.extend(args);
        text(&bin().args(full).output().unwrap()).2
    };
    assert_eq!(code(&["true"]), 0);
    assert_eq!(code(&["false"]), 1);
    assert_eq!(code(&["sh", "-c", "exit 3"]), 3);
    assert_eq!(code(&["sh", "-c", "kill -9 $$"]), 137);
}

#[test]
fn e2e_missing_and_invalid_commands() {
    let run = |args: &[&str]| {
        let mut full = vec!["--path", "/usr/bin", "--"];
        full.extend(args);
        text(&bin().args(full).output().unwrap())
    };
    let (_, err, code) = run(&["definitely-not-a-command"]);
    assert_eq!((code, err.contains("not found")), (127, true));
    let (_, _, code) = run(&["./something"]);
    assert_eq!(code, 125);
    let (_, _, code) = run(&["/tmp/anything"]);
    assert_eq!(code, 125, "absolute path outside approved dirs");
    let (_, _, code) = run(&["/etc/passwd"]);
    assert_eq!(code, 125);
}

#[test]
fn e2e_path_validation_errors() {
    let run = |path: &str| text(&bin().args(["--path", path, "--", "true"]).output().unwrap());
    for bad in ["relative", ".", "/usr/bin:/tmp", "/does/not/exist", "/usr/../usr/bin", "/tmp", "/usr/bin,,/bin"] {
        let (_, err, code) = run(bad);
        assert_ne!(code, 0, "{bad} must be rejected");
        assert!(err.contains("env-sandbox: error"), "{bad}: {err}");
    }
}

#[test]
fn e2e_no_shell_injection_through_arguments() {
    let out = bin()
        .args(["--path", "/usr/bin", "--", "echo", "$(echo INJECTED); echo INJECTED2 `id`"])
        .output()
        .unwrap();
    let (stdout, _, code) = text(&out);
    assert_eq!(code, 0);
    assert_eq!(stdout, "$(echo INJECTED); echo INJECTED2 `id`\n");
}

#[test]
fn e2e_arguments_that_look_like_options_reach_the_child() {
    let out = bin()
        .args(["--path", "/usr/bin", "--", "echo", "--help", "--version", "--path"])
        .output()
        .unwrap();
    assert_eq!(text(&out).0, "--help --version --path\n");
}

#[test]
fn e2e_stdout_stderr_and_stdin_are_preserved() {
    let out = bin()
        .args(["--path", "/usr/bin", "--", "sh", "-c", "echo OUT; echo ERR >&2"])
        .output()
        .unwrap();
    let (stdout, stderr, _) = text(&out);
    assert_eq!(stdout, "OUT\n");
    assert_eq!(stderr, "ERR\n");

    let mut child = bin()
        .args(["--path", "/usr/bin", "--", "cat"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"hello stdin").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(text(&out).0, "hello stdin");
}

#[test]
fn e2e_help_version_and_usage() {
    let (out, _, code) = text(&bin().arg("--help").output().unwrap());
    assert_eq!(code, 0);
    assert!(out.contains("--allow") && out.contains("--path"));
    let (out, _, code) = text(&bin().arg("--version").output().unwrap());
    assert_eq!(code, 0);
    assert!(out.starts_with("env-sandbox "));
    let (_, err, code) = text(&bin().output().unwrap());
    assert_eq!(code, 2);
    assert!(err.contains("--help"));
}

#[test]
fn e2e_risk_report_flags_hostile_environment() {
    let out = bin()
        .env("LD_PRELOAD", "/nonexistent.so")
        .env("PATH", ".:/usr/bin")
        .arg("--risk-report")
        .output()
        .unwrap();
    let (stdout, _, code) = text(&out);
    assert_eq!(code, 0);
    assert!(stdout.contains("LD_PRELOAD"));
    assert!(stdout.contains("relative entry"));
}
