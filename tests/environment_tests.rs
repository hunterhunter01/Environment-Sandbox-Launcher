//! Tests for src/environment.rs and the risk scorer (src/risk.rs).

use env_sandbox::environment::*;
use env_sandbox::error::SandboxError;
use env_sandbox::risk::*;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use tempfile::tempdir;

fn parent(pairs: &[(&str, &str)]) -> EnvMap {
    pairs
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect()
}

fn s(items: &[&str]) -> Vec<String> {
    items.iter().map(|x| x.to_string()).collect()
}

fn dirs() -> Vec<PathBuf> {
    vec![PathBuf::from("/usr/bin"), PathBuf::from("/bin")]
}

// ---------- list parsing ----------

#[test]
fn parse_list_splits_on_commas() {
    assert_eq!(parse_list("HOME,LANG", "allow").unwrap(), s(&["HOME", "LANG"]));
    assert_eq!(parse_list("HOME", "allow").unwrap(), s(&["HOME"]));
}

#[test]
fn parse_list_rejects_empty_items() {
    for raw in ["", ",", "A,,B", "A,", ",A"] {
        assert!(
            matches!(parse_list(raw, "allow"), Err(SandboxError::EmptyListItem("allow"))),
            "{raw:?} must be rejected"
        );
    }
}

// ---------- PATH construction ----------

#[test]
fn path_is_joined_with_colons_in_order() {
    let v = build_path_value(&dirs()).unwrap();
    assert_eq!(v, OsString::from("/usr/bin:/bin"));
}

#[test]
fn path_with_single_dir_has_no_separator() {
    assert_eq!(
        build_path_value(&[PathBuf::from("/usr/bin")]).unwrap(),
        OsString::from("/usr/bin")
    );
}

#[test]
fn path_builder_refuses_empty_list_and_bad_entries() {
    assert!(matches!(build_path_value(&[]), Err(SandboxError::NoPathDirectories)));
    assert!(matches!(
        build_path_value(&[PathBuf::from("/a:/b")]),
        Err(SandboxError::InvalidPathEntry { .. })
    ));
    assert!(matches!(
        build_path_value(&[PathBuf::from("")]),
        Err(SandboxError::InvalidPathEntry { .. })
    ));
}

// ---------- allow-list enforcement ----------

#[test]
fn only_allowed_variables_are_copied() {
    let p = parent(&[("HOME", "/root"), ("SECRET_TOKEN", "hunter2"), ("LANG", "C")]);
    let env = build_environment(&s(&["HOME", "LANG"]), &dirs(), &p).unwrap();
    assert_eq!(env.get(OsStr::new("HOME")).unwrap(), "/root");
    assert_eq!(env.get(OsStr::new("LANG")).unwrap(), "C");
    assert!(env.get(OsStr::new("SECRET_TOKEN")).is_none());
    assert_eq!(env.len(), 3, "HOME, LANG, PATH and nothing else");
}

#[test]
fn parent_path_is_never_inherited() {
    let p = parent(&[("PATH", "/tmp/evil:/usr/bin")]);
    let env = build_environment(&[], &dirs(), &p).unwrap();
    assert_eq!(env.get(OsStr::new("PATH")).unwrap(), "/usr/bin:/bin");
}

#[test]
fn unset_allowed_variable_is_simply_absent() {
    let env = build_environment(&s(&["HOME"]), &dirs(), &parent(&[])).unwrap();
    assert!(env.get(OsStr::new("HOME")).is_none());
}

#[test]
fn empty_allow_list_yields_only_path() {
    let p = parent(&[("HOME", "/root"), ("LANG", "C")]);
    let env = build_environment(&[], &dirs(), &p).unwrap();
    assert_eq!(env.keys().collect::<Vec<_>>(), vec![OsStr::new("PATH")]);
}

#[test]
fn duplicate_allow_entries_are_harmless() {
    let p = parent(&[("HOME", "/root")]);
    let env = build_environment(&s(&["HOME", "HOME"]), &dirs(), &p).unwrap();
    assert_eq!(env.len(), 2);
}

#[test]
fn dangerous_allow_entry_fails_even_if_unset_in_parent() {
    for bad in ["LD_PRELOAD", "LD_LIBRARY_PATH", "LD_AUDIT", "LD_DEBUG", "PYTHONPATH", "BASH_ENV"] {
        let r = build_environment(&s(&["HOME", bad]), &dirs(), &parent(&[("HOME", "/h")]));
        assert!(
            matches!(r, Err(SandboxError::DangerousVariable(ref n)) if n == bad),
            "{bad} must be rejected, got {r:?}"
        );
    }
}

#[test]
fn allowing_path_is_rejected() {
    let r = build_environment(&s(&["PATH"]), &dirs(), &parent(&[("PATH", "/x")]));
    assert!(matches!(r, Err(SandboxError::ReservedVariable(_))));
}

#[test]
fn invalid_allow_names_are_rejected() {
    for bad in ["A=B", "", "1X", "A B", "A\nB"] {
        let r = build_environment(&s(&[bad]), &dirs(), &parent(&[]));
        assert!(
            matches!(r, Err(SandboxError::InvalidEnvName { .. })),
            "{bad:?} must be rejected"
        );
    }
}

#[test]
fn values_are_preserved_byte_for_byte() {
    let tricky: &[&[u8]] = &[
        b"$(rm -rf /)",
        b"`id`",
        b"a b  c",
        b"line1\nline2",
        b"=leading-equals",
        b"",
        b"\xff\xfe-not-utf8",
        b"() { :; }; echo pwned",
    ];
    for raw in tricky {
        let mut p = EnvMap::new();
        p.insert(OsString::from("DATA"), OsString::from_vec(raw.to_vec()));
        let env = build_environment(&s(&["DATA"]), &dirs(), &p).unwrap();
        assert_eq!(env.get(OsStr::new("DATA")).unwrap().as_bytes(), *raw);
    }
}

#[test]
fn allow_check_precedes_copying() {
    // Even with a perfectly valid HOME in the list, one bad entry aborts all.
    let r = build_environment(&s(&["HOME", "LD_PRELOAD"]), &dirs(), &parent(&[("HOME", "/h")]));
    assert!(r.is_err());
}

// ---------- risk scoring ----------

fn level_of(pairs: &[(&str, &str)]) -> RiskReport {
    assess_environment(&parent(pairs))
}

#[test]
fn clean_environment_scores_zero() {
    let r = level_of(&[("HOME", "/root"), ("LANG", "C"), ("PATH", "/usr/bin:/bin")]);
    assert_eq!(r.score, 0);
    assert_eq!(r.level, RiskLevel::Low);
    assert!(r.findings.is_empty());
}

#[test]
fn ld_preload_alone_is_high() {
    let r = level_of(&[("LD_PRELOAD", "/tmp/x.so")]);
    assert_eq!(r.score, 40);
    assert_eq!(r.level, RiskLevel::High);
}

#[test]
fn scores_add_up_and_are_capped() {
    let r = level_of(&[
        ("LD_PRELOAD", "x"),
        ("LD_LIBRARY_PATH", "/tmp"),
        ("LD_AUDIT", "y"),
        ("BASH_ENV", "z"),
    ]);
    assert_eq!(r.score, MAX_SCORE);
    assert_eq!(r.level, RiskLevel::Critical);
}

#[test]
fn medium_variable_is_medium() {
    let r = level_of(&[("LOCPATH", "/tmp")]);
    assert_eq!((r.score, r.level), (8, RiskLevel::Low));
    let r = level_of(&[("LOCPATH", "/tmp"), ("NLSPATH", "/tmp")]);
    assert_eq!((r.score, r.level), (16, RiskLevel::Medium));
}

#[test]
fn empty_and_relative_path_entries_are_penalised() {
    let r = level_of(&[("PATH", "/usr/bin::bin:.")]);
    // empty, "bin", "." => 3 findings
    assert_eq!(r.findings.len(), 3);
    assert_eq!(r.score, 3 * PATH_ENTRY_WEIGHT);
}

#[test]
fn world_writable_path_entry_is_penalised() {
    let d = tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o777)).unwrap();
    let r = level_of(&[("PATH", d.path().to_str().unwrap())]);
    assert_eq!(r.score, PATH_ENTRY_WEIGHT);
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let r = level_of(&[("PATH", d.path().to_str().unwrap())]);
    assert_eq!(r.score, 0);
}

#[test]
fn level_thresholds() {
    assert_eq!(RiskLevel::from_score(0), RiskLevel::Low);
    assert_eq!(RiskLevel::from_score(9), RiskLevel::Low);
    assert_eq!(RiskLevel::from_score(10), RiskLevel::Medium);
    assert_eq!(RiskLevel::from_score(39), RiskLevel::Medium);
    assert_eq!(RiskLevel::from_score(40), RiskLevel::High);
    assert_eq!(RiskLevel::from_score(69), RiskLevel::High);
    assert_eq!(RiskLevel::from_score(70), RiskLevel::Critical);
    assert_eq!(RiskLevel::from_score(100), RiskLevel::Critical);
}

#[test]
fn sanitised_environment_always_scores_zero() {
    // The sanitiser's whole purpose, expressed as a property.
    let hostile = parent(&[
        ("LD_PRELOAD", "/tmp/x.so"),
        ("PYTHONPATH", "/tmp"),
        ("PATH", ".:/tmp"),
        ("HOME", "/root"),
    ]);
    assert!(assess_environment(&hostile).score >= 70);
    let clean = build_environment(&s(&["HOME"]), &[PathBuf::from("/usr/bin")], &hostile).unwrap();
    assert_eq!(assess_environment(&clean).score, 0);
}

#[test]
fn report_display_is_readable() {
    let text = level_of(&[("LD_PRELOAD", "x")]).to_string();
    assert!(text.contains("40/100"));
    assert!(text.contains("HIGH"));
    assert!(text.contains("LD_PRELOAD"));
}
