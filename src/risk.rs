//! Bonus feature: environment risk scoring.
//!
//! # Algorithm
//!
//! The score estimates how dangerous it would be to run a program with the
//! *inherited* environment. It is a weighted sum, capped at 100:
//!
//! * every variable on the deny list adds its [`Severity::weight`]
//!   (Critical 40, High 20, Medium 8);
//! * every problematic `PATH` entry adds 10: an empty entry or a relative entry
//!   (both mean "search the current directory") and every existing directory
//!   that is writable by group/others.
//!
//! The total maps to a level: `< 10` Low, `< 40` Medium, `< 70` High, else
//! Critical. A single `LD_PRELOAD` (40) is therefore already High, two Critical
//! findings are Critical.
//!
//! # Why it helps
//!
//! It turns "something looks off" into an explainable, reproducible number so a
//! user can see *why* the sandbox refuses to inherit the environment, and so
//! the sanitiser's value can be measured (the score of the sanitised
//! environment is always 0).
//!
//! # Limitations
//!
//! The weights are heuristics, not a proven metric. Unknown dangerous variables
//! (application-specific hooks) score 0. The score says nothing about the
//! program being executed.

use crate::environment::EnvMap;
use crate::validator::danger_severity;
use std::fmt;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub const PATH_ENTRY_WEIGHT: u32 = 10;
pub const MAX_SCORE: u32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

impl RiskLevel {
    pub fn from_score(score: u32) -> Self {
        match score {
            0..=9 => RiskLevel::Low,
            10..=39 => RiskLevel::Medium,
            40..=69 => RiskLevel::High,
            _ => RiskLevel::Critical,
        }
    }
}

impl fmt::Display for RiskLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RiskLevel::Low => "LOW",
            RiskLevel::Medium => "MEDIUM",
            RiskLevel::High => "HIGH",
            RiskLevel::Critical => "CRITICAL",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub subject: String,
    pub reason: String,
    pub points: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskReport {
    pub score: u32,
    pub level: RiskLevel,
    pub findings: Vec<Finding>,
}

/// Score an environment snapshot. Pure apart from `stat` calls on PATH entries.
pub fn assess_environment(env: &EnvMap) -> RiskReport {
    let mut findings = Vec::new();

    for (key, _) in env.iter() {
        let Some(name) = key.to_str() else { continue };
        if let Some(sev) = danger_severity(name) {
            findings.push(Finding {
                subject: name.to_string(),
                reason: format!("{sev:?} severity variable is set"),
                points: sev.weight(),
            });
        }
    }

    if let Some(path_value) = env.get(std::ffi::OsStr::new("PATH")) {
        for entry in path_value.as_bytes().split(|b| *b == b':') {
            let text = String::from_utf8_lossy(entry).into_owned();
            if entry.is_empty() {
                findings.push(Finding {
                    subject: "PATH".into(),
                    reason: "empty entry (means current directory)".into(),
                    points: PATH_ENTRY_WEIGHT,
                });
            } else if entry[0] != b'/' {
                findings.push(Finding {
                    subject: "PATH".into(),
                    reason: format!("relative entry {text:?}"),
                    points: PATH_ENTRY_WEIGHT,
                });
            } else if let Ok(meta) = fs::metadata(Path::new(std::ffi::OsStr::from_bytes(entry))) {
                let sticky = meta.mode() & 0o1000 != 0;
                if meta.mode() & 0o022 != 0 && !sticky {
                    findings.push(Finding {
                        subject: "PATH".into(),
                        reason: format!("entry {text:?} is writable by group/others"),
                        points: PATH_ENTRY_WEIGHT,
                    });
                }
            }
        }
    }

    let score = findings.iter().map(|f| f.points).sum::<u32>().min(MAX_SCORE);
    RiskReport {
        score,
        level: RiskLevel::from_score(score),
        findings,
    }
}

impl fmt::Display for RiskReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Environment risk score: {}/{} ({})", self.score, MAX_SCORE, self.level)?;
        if self.findings.is_empty() {
            writeln!(f, "No findings.")?;
        }
        for finding in &self.findings {
            writeln!(f, "  +{:<3} {}: {}", finding.points, finding.subject, finding.reason)?;
        }
        Ok(())
    }
}
