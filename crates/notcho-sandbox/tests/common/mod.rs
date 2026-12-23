//! Helpers that wait for a sandbox's answers, so tests read top to bottom.

#![allow(dead_code, reason = "each test file uses a different subset")]

use std::sync::{Arc, mpsc};
use std::time::Duration;

use notcho_protocol::permission::Permission;
use notcho_sandbox::{
    Answered, CpuClock, Done, FakeJob, JobError, Load, Outbound, Outbox, QuickJsEngine, Sandbox,
    ScriptEngine,
};
use serde_json::Value as Json;

/// Long enough for a slow CI machine; a hung sandbox fails the test instead of hanging it.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);

/// The id every test sandbox's plugin has.
pub const PLUGIN_ID: &str = "dev.notcho.test";

/// What a sandbox started by [`start_declaring`] loads.
pub fn load_of(bundle: &str, declared: &[Permission]) -> Load {
    Load {
        plugin: PLUGIN_ID.to_owned(),
        bundle: bundle.to_owned(),
        declared: declared.to_vec(),
        source_map: None,
    }
}

/// The job a fake engine records for a sandbox started by [`start_declaring`].
pub fn load_job(bundle: &str, declared: &[Permission]) -> FakeJob {
    FakeJob::Load(load_of(bundle, declared))
}

/// A `Done` and the receiver its single answer arrives on.
pub fn answer() -> (Done, mpsc::Receiver<Result<(), JobError>>) {
    let (tx, rx) = mpsc::channel();
    let done: Done = Box::new(move |outcome| tx.send(outcome).expect("the test is waiting"));
    (done, rx)
}

/// An `Answered` and the receiver its single answer arrives on.
pub fn answered() -> (Answered, mpsc::Receiver<Result<Json, JobError>>) {
    let (tx, rx) = mpsc::channel();
    // The test may have stopped waiting, e.g. for a call answered only when the sandbox stops.
    let answered: Answered = Box::new(move |outcome| _ = tx.send(outcome));
    (answered, rx)
}

/// Waits for the one answer on `rx`, and checks that no second one follows.
pub fn wait<T>(rx: &mpsc::Receiver<T>) -> T {
    let outcome = rx.recv_timeout(ANSWER_WITHIN).expect("the sandbox answers");
    assert!(rx.try_recv().is_err(), "answered twice");
    outcome
}

/// Starts a sandbox with `bundle` and waits for the load outcome. What the plugin sends is
/// ignored; [`start`] keeps it.
pub fn load(engine: &dyn ScriptEngine, bundle: &str) -> (Box<dyn Sandbox>, Result<(), JobError>) {
    let (sandbox, loaded, _) = start(engine, bundle);
    (sandbox, loaded)
}

/// Starts a sandbox with `bundle`, declaring no permissions, and waits for the load outcome.
pub fn start(
    engine: &dyn ScriptEngine,
    bundle: &str,
) -> (
    Box<dyn Sandbox>,
    Result<(), JobError>,
    mpsc::Receiver<Outbound>,
) {
    start_declaring(engine, bundle, &[])
}

/// Starts a sandbox with `bundle` and `declared` permissions and waits for the load outcome.
pub fn start_declaring(
    engine: &dyn ScriptEngine,
    bundle: &str,
    declared: &[Permission],
) -> (
    Box<dyn Sandbox>,
    Result<(), JobError>,
    mpsc::Receiver<Outbound>,
) {
    start_loading(engine, load_of(bundle, declared))
}

/// Starts a sandbox with `load` and waits for the load outcome. The receiver gets what the plugin
/// sends, and disconnects when the sandbox stops.
pub fn start_loading(
    engine: &dyn ScriptEngine,
    load: Load,
) -> (
    Box<dyn Sandbox>,
    Result<(), JobError>,
    mpsc::Receiver<Outbound>,
) {
    let (done, rx) = answer();
    let (tx, sent) = mpsc::channel();
    // The test may stop listening first; what the plugin sends then has nowhere to go.
    let outbox: Outbox = Box::new(move |message| _ = tx.send(message));
    let sandbox = engine.start(load, done, outbox);
    (sandbox, wait(&rx), sent)
}

/// Waits until the sandbox that sends on `sent` has stopped, and returns what it sent until then.
pub fn stopped(sent: &mpsc::Receiver<Outbound>) -> Vec<Outbound> {
    let mut messages = Vec::new();
    while let Ok(message) = sent.recv_timeout(ANSWER_WITHIN) {
        messages.push(message);
    }
    messages
}

/// The next message on `sent`, waiting at most as long as for an answer.
pub fn next_sent(sent: &mpsc::Receiver<Outbound>) -> Outbound {
    sent.recv_timeout(ANSWER_WITHIN)
        .expect("the sandbox sends a message")
}

/// The next message on `sent`, which must be a failure, without the stack of a [`JobError::Threw`].
pub fn next_failure(sent: &mpsc::Receiver<Outbound>) -> JobError {
    match next_sent(sent) {
        Outbound::Failed(error) => without_stack(error),
        other => panic!("want a failure, got {other:?}"),
    }
}

/// `error`, without the stack a [`JobError::Threw`] has on the lines after its message.
pub fn without_stack(error: JobError) -> JobError {
    match error {
        JobError::Threw(text) => JobError::Threw(
            text.split("\n    at ")
                .next()
                .unwrap_or_default()
                .to_owned(),
        ),
        other => other,
    }
}

/// Calls `method` with `args` and waits for the outcome.
pub fn call_with(sandbox: &dyn Sandbox, method: &str, args: Vec<Json>) -> Result<Json, JobError> {
    let (answered, rx) = answered();
    sandbox.call(method.to_owned(), args, answered);
    wait(&rx)
}

/// Calls `method` without arguments and waits for the outcome, ignoring its value.
pub fn call(sandbox: &dyn Sandbox, method: &str) -> Result<(), JobError> {
    call_with(sandbox, method, Vec::new()).map(drop)
}

/// The `Threw` message, without its stack, or a panic naming what came instead.
pub fn threw<T: std::fmt::Debug>(outcome: Result<T, JobError>) -> String {
    threw_in_full(outcome.map_err(without_stack))
}

/// The `Threw` message with its stack, or a panic naming what came instead.
pub fn threw_in_full<T: std::fmt::Debug>(outcome: Result<T, JobError>) -> String {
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

/// A CPU clock under which a job's CPU limit never fires.
pub fn unlimited_cpu() -> Arc<dyn CpuClock> {
    Arc::new(StoppedCpuClock)
}

/// The real engine without a CPU limit, for tests about something else that take a while.
pub fn without_cpu_limit() -> QuickJsEngine {
    QuickJsEngine::with_cpu_clock(unlimited_cpu())
}
