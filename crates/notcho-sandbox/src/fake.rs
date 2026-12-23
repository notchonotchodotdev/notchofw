//! The scripted fake engine (spec §3.2): answers every job at once with the next scripted outcome.
//! It runs no plugin code; [`FakeEngine::send`] stands in for what a plugin sends unasked.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission;
use serde_json::Value as Json;

use crate::port::{Answered, Done, HostError, JobError, Outbound, Outbox, Sandbox, ScriptEngine};

/// A job the fake was given, in order across all its sandboxes.
#[derive(Debug, Clone, PartialEq)]
pub enum FakeJob {
    /// A sandbox started with this bundle and these declared permissions.
    Load(String, Vec<Permission>),
    /// A sandbox was asked to call this method with these arguments.
    Call(String, Vec<Json>),
    /// A sandbox got the reply to this host call.
    Reply(RequestId, Result<Json, HostError>),
    /// A sandbox was woken.
    Wake,
}

#[derive(Default)]
struct Script {
    outcomes: VecDeque<Result<Json, JobError>>,
    jobs: Vec<FakeJob>,
    /// The latest sandbox's outbox.
    outbox: Option<Outbox>,
}

/// Answers each job with the next scripted outcome, or `Ok(null)` once the script runs out. A
/// load's value is ignored. Like the real engine, a sandbox whose load failed answers every later
/// job with [`JobError::Crashed`].
#[derive(Default, Clone)]
pub struct FakeEngine(Arc<Mutex<Script>>);

impl FakeEngine {
    /// A fake that answers jobs with `outcomes`, in order.
    #[must_use]
    pub fn new(outcomes: impl IntoIterator<Item = Result<Json, JobError>>) -> Self {
        Self(Arc::new(Mutex::new(Script {
            outcomes: outcomes.into_iter().collect(),
            ..Script::default()
        })))
    }

    /// Sends `message` from the latest sandbox, as its plugin would: a failing timer, a frame or a
    /// host call. Does nothing before a sandbox starts.
    pub fn send(&self, message: Outbound) {
        if let Some(outbox) = &mut lock(&self.0).outbox {
            outbox(message);
        }
    }

    /// Every job given so far.
    #[must_use]
    pub fn jobs(&self) -> Vec<FakeJob> {
        lock(&self.0).jobs.clone()
    }

    fn record(&self, job: FakeJob) {
        lock(&self.0).jobs.push(job);
    }

    fn answer(&self, job: FakeJob) -> Result<Json, JobError> {
        let mut script = lock(&self.0);
        script.jobs.push(job);
        script.outcomes.pop_front().unwrap_or(Ok(Json::Null))
    }
}

impl ScriptEngine for FakeEngine {
    fn start(
        &self,
        bundle: String,
        declared: Vec<Permission>,
        loaded: Done,
        outbox: Outbox,
    ) -> Box<dyn Sandbox> {
        lock(&self.0).outbox = Some(outbox);
        let outcome = self.answer(FakeJob::Load(bundle, declared)).map(drop);
        let stopped = outcome.is_err();
        loaded(outcome);
        Box::new(FakeSandbox {
            engine: self.clone(),
            stopped: Cell::new(stopped),
        })
    }
}

struct FakeSandbox {
    engine: FakeEngine,
    stopped: Cell<bool>,
}

impl Sandbox for FakeSandbox {
    fn call(&self, method: String, args: Vec<Json>, answered: Answered) {
        if self.stopped.get() {
            return answered(Err(JobError::Crashed));
        }
        let outcome = self.engine.answer(FakeJob::Call(method, args));
        self.stopped
            .set(outcome.as_ref().is_err_and(JobError::stops_sandbox));
        answered(outcome);
    }

    fn reply(&self, id: RequestId, outcome: Result<Json, HostError>) {
        self.engine.record(FakeJob::Reply(id, outcome));
    }

    fn wake(&self) {
        self.engine.record(FakeJob::Wake);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every update leaves the guarded value consistent, so a panic elsewhere can't break it.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
