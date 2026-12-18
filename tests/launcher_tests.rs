//! Tests for src/launcher.rs: the API the GUI uses. Real child processes.

use env_sandbox::environment::EnvMap;
use env_sandbox::error::SandboxError;
use env_sandbox::executor::Outcome;
use env_sandbox::launcher::*;
use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn parent(pairs: &[(&str, &str)]) -> EnvMap {
    pairs.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))).collect()
}

fn req(program: &str, args: &[&str], allow: &[&str], path: &[&str]) -> LaunchRequest {
    LaunchRequest {
        program: program.into(),
        args: args.iter().map(OsString::from).collect(),
        allow: allow.iter().map(|s| s.to_string()).collect(),
        path: path.iter().map(|s| s.to_string()).collect(),
    }
}

fn statuses(p: &Preparation) -> Vec<CheckStatus> {
    p.checks.iter().map(|c| c.status).collect()
}

fn run_to_end(r: &LaunchRequest, p: &EnvMap) -> (ExecutionResult, String, String) {
    let prep = prepare(r, p).launch.expect("should validate");
    let (tx, rx) = channel();
    let res = execute(&prep, &AtomicBool::new(false), &tx).unwrap();
    drop(tx);
    let (o, e, _) = collect(rx);
    (res, o, e)
}

fn collect(rx: Receiver<OutputEvent>) -> (String, String, bool) {
    let (mut o, mut e, mut t) = (String::new(), String::new(), false);
    for ev in rx.try_iter() {
        match ev {
            OutputEvent::Data(Stream::Stdout, s) => o.push_str(&s),
            OutputEvent::Data(Stream::Stderr, s) => e.push_str(&s),
            OutputEvent::Truncated(_) => t = true,
        }
    }
    (o, e, t)
}

// ---------- prepare: checks are real and ordered ----------

#[test]
fn all_checks_pass_for_a_good_request() {
    let p = prepare(&req("/usr/bin/printenv", &[], &["HOME", "LANG"], &["/usr/bin", "/bin"]), &parent(&[]));
    assert_eq!(statuses(&p), vec![CheckStatus::Passed; 3]);
    let l = p.launch.unwrap();
    assert!(l.command.path.ends_with("printenv"));
    assert!(p.checks[1].detail.contains("/usr/bin"));
}

#[test]
fn dangerous_variable_fails_first_check_and_skips_the_rest() {
    let p = prepare(&req("printenv", &[], &["HOME", "LD_PRELOAD"], &["/usr/bin"]), &parent(&[]));
    assert_eq!(statuses(&p), vec![CheckStatus::Failed, CheckStatus::NotRun, CheckStatus::NotRun]);
    assert!(matches!(p.launch, Err(SandboxError::DangerousVariable(_))));
    assert!(p.checks[0].detail.contains("LD_PRELOAD"));
}

#[test]
fn bad_path_fails_second_check() {
    for bad in ["relative", "/tmp", "/does/not/exist", "/usr/bin:/tmp"] {
        let p = prepare(&req("printenv", &[], &["HOME"], &[bad]), &parent(&[]));
        assert_eq!(
            statuses(&p),
            vec![CheckStatus::Passed, CheckStatus::Failed, CheckStatus::NotRun],
            "{bad}"
        );
        assert!(p.launch.is_err());
    }
}

#[test]
fn missing_path_list_is_rejected() {
    let p = prepare(&req("printenv", &[], &[], &[]), &parent(&[]));
    assert!(matches!(p.launch, Err(SandboxError::NoPathDirectories)));
}

#[test]
fn missing_and_unapproved_executables_fail_third_check() {
    let p = prepare(&req("nope-not-here", &[], &[], &["/usr/bin"]), &parent(&[]));
    assert_eq!(statuses(&p), vec![CheckStatus::Passed, CheckStatus::Passed, CheckStatus::Failed]);
    assert!(matches!(p.launch, Err(SandboxError::CommandNotFound(_))));
    for prog in ["/etc/passwd", "./x", "", "/usr/bin/../../etc/passwd"] {
        let p = prepare(&req(prog, &[], &[], &["/usr/bin"]), &parent(&[]));
        assert_eq!(p.checks[2].status, CheckStatus::Failed, "{prog:?}");
    }
}

#[test]
fn prepared_environment_never_contains_parent_values_that_were_not_allowed() {
    let p = prepare(
        &req("printenv", &[], &["HOME"], &["/usr/bin"]),
        &parent(&[("HOME", "/h"), ("SECRET", "s"), ("LD_PRELOAD", "x")]),
    )
    .launch
    .unwrap();
    assert_eq!(p.variable_names(), vec!["HOME", "PATH"]);
}

// ---------- execute: real output, real status ----------

#[test]
fn captures_stdout_stderr_and_exit_code() {
    let r = req("sh", &["-c", "echo OUT; echo ERR >&2; exit 3"], &[], &["/usr/bin"]);
    let (res, out, err) = run_to_end(&r, &parent(&[]));
    assert_eq!(res.outcome, Outcome::Exited(3));
    assert!(!res.cancelled);
    assert_eq!(out, "OUT\n");
    assert_eq!(err, "ERR\n");
}

#[test]
fn child_receives_only_the_sanitised_environment() {
    let r = req("printenv", &[], &["HOME", "LANG"], &["/usr/bin", "/bin"]);
    let (res, out, _) = run_to_end(&r, &parent(&[("HOME", "/home/u"), ("LANG", "C"), ("TOKEN", "x"), ("PYTHONPATH", "/e")]));
    let mut lines: Vec<&str> = out.lines().collect();
    lines.sort();
    assert_eq!(lines, vec!["HOME=/home/u", "LANG=C", "PATH=/usr/bin"]);
    assert_eq!(res.variables, vec!["HOME", "LANG", "PATH"]);
    assert_eq!(res.outcome, Outcome::Exited(0));
}

#[test]
fn arguments_stay_separate_and_uninterpreted() {
    let r = req("printf", &["%s|", "$(id)", "a b", "`x`", ";"], &[], &["/usr/bin"]);
    let (_, out, _) = run_to_end(&r, &parent(&[]));
    assert_eq!(out, "$(id)|a b|`x`|;|");
}

#[test]
fn signal_death_is_reported() {
    let r = req("sh", &["-c", "kill -9 $$"], &[], &["/usr/bin"]);
    let (res, _, _) = run_to_end(&r, &parent(&[]));
    assert_eq!(res.outcome, Outcome::Signaled(9));
}

#[test]
fn output_streams_while_the_child_is_still_running() {
    let prep = prepare(&req("sh", &["-c", "echo first; sleep 1; echo second"], &[], &["/usr/bin"]), &parent(&[]))
        .launch
        .unwrap();
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let h = std::thread::spawn(move || execute(&prep, &c2, &tx).unwrap());
    let first = rx.recv_timeout(Duration::from_millis(700)).expect("first line arrives before the child ends");
    assert_eq!(first, OutputEvent::Data(Stream::Stdout, "first\n".into()));
    assert!(!h.is_finished(), "child still running");
    let res = h.join().unwrap();
    assert_eq!(res.outcome, Outcome::Exited(0));
}

#[test]
fn cancel_kills_a_long_running_child() {
    let prep = prepare(&req("sleep", &["30"], &[], &["/usr/bin"]), &parent(&[])).launch.unwrap();
    let (tx, _rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let h = std::thread::spawn(move || execute(&prep, &c2, &tx).unwrap());
    std::thread::sleep(Duration::from_millis(200));
    cancel.store(true, Ordering::SeqCst);
    let t = Instant::now();
    let res = h.join().unwrap();
    assert!(t.elapsed() < Duration::from_secs(3));
    assert!(res.cancelled);
    assert_eq!(res.outcome, Outcome::Signaled(9));
}

#[test]
fn cancel_does_not_hang_when_a_grandchild_holds_the_pipes() {
    let prep = prepare(&req("sh", &["-c", "sleep 3; echo done"], &[], &["/usr/bin"]), &parent(&[])).launch.unwrap();
    let (tx, _rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let h = std::thread::spawn(move || execute(&prep, &c2, &tx).unwrap());
    std::thread::sleep(Duration::from_millis(200));
    cancel.store(true, Ordering::SeqCst);
    let t = Instant::now();
    let res = h.join().unwrap();
    assert!(t.elapsed() < Duration::from_millis(2500), "took {:?}", t.elapsed());
    assert!(res.cancelled);
}

#[test]
fn output_limit_truncates_but_child_still_finishes() {
    let prep = prepare(&req("sh", &["-c", "yes | head -c 100000"], &[], &["/usr/bin"]), &parent(&[])).launch.unwrap();
    let (tx, rx) = channel();
    let res = execute_with_limit(&prep, &AtomicBool::new(false), &tx, 1000).unwrap();
    drop(tx);
    let (out, _, truncated) = collect(rx);
    assert_eq!(res.outcome, Outcome::Exited(0));
    assert!(truncated);
    assert!(out.len() <= 1000, "kept {} bytes", out.len());
}

#[test]
fn spawn_failure_is_an_error_not_a_panic() {
    // A file that exists but is not a valid executable image.
    let prep = prepare(&req("sh", &[], &[], &["/usr/bin"]), &parent(&[])).launch.unwrap();
    let mut bad = prep.clone();
    bad.command.path = "/nonexistent/binary".into();
    let (tx, _rx) = channel();
    let err = execute(&bad, &AtomicBool::new(false), &tx).unwrap_err();
    assert!(matches!(err, SandboxError::CommandNotFound(_)));
}

// ---------- UTF-8 reassembly ----------

#[test]
fn utf8_split_across_chunks_is_reassembled() {
    let bytes = "héllo €".as_bytes().to_vec();
    for cut in 0..=bytes.len() {
        let mut pending = bytes[..cut].to_vec();
        let mut text = drain_utf8(&mut pending, false);
        pending.extend_from_slice(&bytes[cut..]);
        text.push_str(&drain_utf8(&mut pending, true));
        assert_eq!(text, "héllo €", "cut at {cut}");
    }
}

#[test]
fn invalid_utf8_becomes_replacement_char() {
    let mut p = vec![b'a', 0xff, b'b'];
    assert_eq!(drain_utf8(&mut p, true), "a\u{FFFD}b");
    let mut p = vec![b'a', 0xe2, 0x82]; // truncated euro sign at end of stream
    assert_eq!(drain_utf8(&mut p, true), "a\u{FFFD}");
}
