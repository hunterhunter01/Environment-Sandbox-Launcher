//! Background execution. A worker thread calls the core's `launcher::execute`;
//! the UI thread only polls. No egui types here, so it is testable headlessly.

use env_sandbox::error::SandboxError;
use env_sandbox::launcher::{execute, ExecutionResult, OutputEvent, PreparedLaunch};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;

pub type RunResult = Result<ExecutionResult, SandboxError>;

pub struct Runner {
    output: Receiver<OutputEvent>,
    done: Receiver<RunResult>,
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

#[derive(Default)]
pub struct Polled {
    pub output: Vec<OutputEvent>,
    pub finished: Option<RunResult>,
}

impl Runner {
    pub fn start(prepared: PreparedLaunch) -> Runner {
        let (out_tx, output) = channel();
        let (done_tx, done) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let handle = std::thread::spawn(move || {
            let result = execute(&prepared, &flag, &out_tx);
            let _ = done_tx.send(result);
        });
        Runner { output, done, cancel, handle: Some(handle) }
    }

    /// Ask the worker to kill the child. Returns immediately.
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// Drain everything that arrived since the last call. Output events are
    /// always delivered before the final result.
    pub fn poll(&mut self) -> Polled {
        let mut p = Polled::default();
        p.output.extend(self.output.try_iter());
        match self.done.try_recv() {
            Ok(r) => {
                // Anything the readers sent just before finishing.
                p.output.extend(self.output.try_iter());
                p.finished = Some(r);
                if let Some(h) = self.handle.take() {
                    let _ = h.join();
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                p.finished = Some(Err(SandboxError::Io {
                    context: "execution worker".into(),
                    source: std::io::Error::other("worker thread ended unexpectedly"),
                }));
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use env_sandbox::environment::EnvMap;
    use env_sandbox::executor::Outcome;
    use env_sandbox::launcher::{prepare, LaunchRequest, Stream};
    use std::time::{Duration, Instant};

    fn prepared(program: &str, args: &[&str]) -> PreparedLaunch {
        let req = LaunchRequest {
            program: program.into(),
            args: args.iter().map(|s| s.into()).collect(),
            allow: vec![],
            path: vec!["/usr/bin".into()],
        };
        prepare(&req, &EnvMap::new()).launch.unwrap()
    }

    fn wait(r: &mut Runner) -> (String, RunResult) {
        let mut out = String::new();
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            let p = r.poll();
            for e in p.output {
                if let OutputEvent::Data(Stream::Stdout, s) = e {
                    out.push_str(&s);
                }
            }
            if let Some(res) = p.finished {
                return (out, res);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("runner did not finish");
    }

    #[test]
    fn runs_in_background_and_reports_real_output() {
        let mut r = Runner::start(prepared("echo", &["hello", "world"]));
        let (out, res) = wait(&mut r);
        assert_eq!(out, "hello world\n");
        assert_eq!(res.unwrap().outcome, Outcome::Exited(0));
    }

    #[test]
    fn poll_never_blocks_while_child_runs() {
        let mut r = Runner::start(prepared("sleep", &["1"]));
        let t = Instant::now();
        let p = r.poll();
        assert!(t.elapsed() < Duration::from_millis(100));
        assert!(p.finished.is_none());
        let (_, res) = wait(&mut r);
        assert!(res.is_ok());
    }

    #[test]
    fn stop_kills_the_child() {
        let mut r = Runner::start(prepared("sleep", &["30"]));
        std::thread::sleep(Duration::from_millis(150));
        r.stop();
        let t = Instant::now();
        let (_, res) = wait(&mut r);
        let res = res.unwrap();
        assert!(res.cancelled);
        assert!(t.elapsed() < Duration::from_secs(3));
    }
}
