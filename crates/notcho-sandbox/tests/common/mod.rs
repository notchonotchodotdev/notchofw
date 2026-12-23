//! Helpers that wait for a sandbox's answers, so tests read top to bottom.

#![allow(dead_code, reason = "each test file uses a different subset")]

use std::sync::{Arc, mpsc};
use std::time::Duration;

use notcho_sandbox::{CpuClock, Done, Failed, JobError, QuickJsEngine, Sandbox, ScriptEngine};

/// Long enough for a slow CI machine; a hung sandbox fails the test instead of hanging it.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);

/// A `Done` and the receiver its single answer arrives on.
pub fn answer() -> (Done, mpsc::Receiver<Result<(), JobError>>) {
    let (tx, rx) = mpsc::channel();
    let done: Done = Box::new(move |outcome| tx.send(outcome).expect("the test is waiting"));
    (done, rx)
}

/// Waits for the one answer on `rx`, and checks that no second one follows.
pub fn wait(rx: &mpsc::Receiver<Result<(), JobError>>) -> Result<(), JobError> {
    let outcome = rx.recv_timeout(ANSWER_WITHIN).expect("the sandbox answers");
    assert!(rx.try_recv().is_err(), "answered twice");
    outcome
}

/// Starts a sandbox with `bundle` and waits for the load outcome. Failures of the jobs the plugin
/// queues itself are ignored; [`start`] keeps them.
pub fn load(engine: &dyn ScriptEngine, bundle: &str) -> (Box<dyn Sandbox>, Result<(), JobError>) {
    let (sandbox, loaded, _) = start(engine, bundle);
    (sandbox, loaded)
}

/// Starts a sandbox with `bundle` and waits for the load outcome. The receiver gets the failures
/// of the jobs the plugin queues itself, such as timers, and disconnects when the sandbox stops.
pub fn start(
    engine: &dyn ScriptEngine,
    bundle: &str,
) -> (
    Box<dyn Sandbox>,
    Result<(), JobError>,
    mpsc::Receiver<JobError>,
) {
    let (done, rx) = answer();
    let (tx, failures) = mpsc::channel();
    // The test may stop listening first; its failures then have nowhere to go.
    let failed: Failed = Box::new(move |error| _ = tx.send(error));
    let sandbox = engine.start(bundle.to_owned(), done, failed);
    (sandbox, wait(&rx), failures)
}

/// The next failure on `failures`, waiting at most as long as for an answer.
pub fn next_failure(failures: &mpsc::Receiver<JobError>) -> JobError {
    failures
        .recv_timeout(ANSWER_WITHIN)
        .expect("the sandbox reports a failure")
}

/// Calls `method` and waits for the outcome.
pub fn call(sandbox: &dyn Sandbox, method: &str) -> Result<(), JobError> {
    let (done, rx) = answer();
    sandbox.call(method.to_owned(), done);
    wait(&rx)
}

/// The `Threw` message, or a panic naming what came instead.
pub fn threw(outcome: Result<(), JobError>) -> String {
    match outcome {
        Err(JobError::Threw(message)) => message,
        other => panic!("want Threw, got {other:?}"),
    }
}

/// A CPU clock that never moves, so a job's CPU limit never fires.
struct StoppedCpuClock;

impl CpuClock for StoppedCpuClock {
    fn thread_time(&self) -> Duration {
        Duration::ZERO
    }
}

/// The real engine without a CPU limit, for tests about something else that take a while.
pub fn without_cpu_limit() -> QuickJsEngine {
    QuickJsEngine::with_cpu_clock(Arc::new(StoppedCpuClock))
}
