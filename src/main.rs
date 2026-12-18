//! Thin binary wrapper: parse -> validate -> build environment -> execute.

use env_sandbox::cli::{self, Action};
use env_sandbox::environment::{build_environment, EnvMap};
use env_sandbox::error::{Result, SandboxError};
use env_sandbox::executor::{self, Outcome};
use env_sandbox::{risk, validator};

fn real_main() -> Result<i32> {
    let action = cli::parse(std::env::args_os().skip(1))?;
    // Snapshot the parent environment once. This is the ONLY place the real
    // environment is read; every later step works on this immutable copy.
    let parent: EnvMap = std::env::vars_os().collect();

    match action {
        Action::Help => {
            print!("{}", cli::HELP);
            Ok(0)
        }
        Action::Version => {
            println!("{}", cli::version_string());
            Ok(0)
        }
        Action::RiskReport => {
            print!("{}", risk::assess_environment(&parent));
            Ok(0)
        }
        Action::Run(cfg) => {
            let dirs = validator::validate_path_dirs(&cfg.path)?;
            let env = build_environment(&cfg.allow, &dirs, &parent)?;
            let resolved = validator::resolve_command(&cfg.command[0], &dirs)?;
            let outcome = executor::run(&resolved, &cfg.command[1..], &env)?;
            if let Outcome::Signaled(sig) = outcome {
                eprintln!("env-sandbox: command terminated by signal {sig}");
            }
            Ok(outcome.exit_code())
        }
    }
}

fn main() {
    let code = match real_main() {
        Ok(code) => code,
        Err(e @ SandboxError::Usage(_)) => {
            eprintln!("env-sandbox: error: {e}\nTry 'env-sandbox --help'.");
            e.exit_code()
        }
        Err(e) => {
            eprintln!("env-sandbox: error: {e}");
            e.exit_code()
        }
    };
    std::process::exit(code);
}
