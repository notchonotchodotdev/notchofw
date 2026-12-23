//! The scripted fake engine (spec §3.2): answers every job at once with the next scripted outcome.
//! It runs no timers; [`FakeEngine::fail`] stands in for a failing one.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::port::{Done, Failed, JobError, Sandbox, ScriptEngine};

/// A job the fake was given, in order across all its sandboxes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeJob {
    /// A sandbox started with this bundle.
    Load(String),
    /// A sandbox was asked to call this method.
    Call(String),
    /// A sandbox was woken.
    Wake,
}

#[derive(Default)]
struct Script {
    outcomes: VecDeque<Result<(), JobError>>,
    jobs: Vec<FakeJob>,
    /// The latest sandbox's failure sink.
    failed: Option<Failed>,
}

/// Answers each job with the next scripted outcome, or `Ok` once the script runs out. Like the
/// real engine, a sandbox whose load failed answers every later job with [`JobError::Crashed`].
#[derive(Default, Clone)]
pub struct FakeEngine(Arc<Mutex<Script>>);

impl FakeEngine {
    /// A fake that answers jobs with `outcomes`, in order.
    #[must_use]
    pub fn new(outcomes: impl IntoIterator<Item = Result<(), JobError>>) -> Self {
        Self(Arc::new(Mutex::new(Script {
            outcomes: outcomes.into_iter().collect(),
            ..Script::default()
        })))
    }

    /// Reports `error` as the failure of a job the latest sandbox queued for itself, as a failing
    /// timer would. Does nothing before a sandbox starts.
    pub fn fail(&self, error: JobError) {
        if let Some(failed) = &mut lock(&self.0).failed {
            failed(error);
        }
    }

    /// Every job given so far.
    #[must_use]
    pub fn jobs(&self) -> Vec<FakeJob> {
        lock(&self.0).jobs.clone()
    }

    fn answer(&self, job: FakeJob) -> Result<(), JobError> {
        let mut script = lock(&self.0);
        script.jobs.push(job);
        script.outcomes.pop_front().unwrap_or(Ok(()))
    }
}

impl ScriptEngine for FakeEngine {
    fn start(&self, bundle: String, loaded: Done, failed: Failed) -> Box<dyn Sandbox> {
        lock(&self.0).failed = Some(failed);
        let outcome = self.answer(FakeJob::Load(bundle));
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
    fn call(&self, method: String, done: Done) {
        if self.stopped.get() {
            return done(Err(JobError::Crashed));
        }
        let outcome = self.engine.answer(FakeJob::Call(method));
        self.stopped
            .set(outcome.as_ref().is_err_and(JobError::stops_sandbox));
        done(outcome);
    }

    fn wake(&self) {
        lock(&self.engine.0).jobs.push(FakeJob::Wake);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every update leaves the guarded value consistent, so a panic elsewhere can't break it.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
