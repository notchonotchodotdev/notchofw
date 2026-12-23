//! The `ScriptEngine` port (spec §3.2): one sandbox per plugin; every job answers through a callback.

/// Receives a job's outcome, once, on the sandbox's thread. The core forwards it to its inbox.
pub type Done = Box<dyn FnOnce(Result<(), JobError>) + Send>;

/// Receives, on the sandbox's thread, the failure of each job the plugin queued for itself, such as
/// a timer's callback. The core treats it like a failed call.
pub type Failed = Box<dyn FnMut(JobError) + Send>;

/// Starts plugin sandboxes. Each one runs on its own thread with its own heap (spec §5.1).
pub trait ScriptEngine: Send + Sync {
    /// Starts a sandbox and loads `bundle`, a single-file ES module whose default export is the
    /// plugin definition (spec §11.2). Returns at once; `loaded` gets the outcome, and `failed` the
    /// failures of the jobs the plugin queues for itself from then on.
    fn start(&self, bundle: String, loaded: Done, failed: Failed) -> Box<dyn Sandbox>;
}

/// A running plugin. Jobs run one at a time, in the order they were sent. Dropping it stops the
/// sandbox once its queued jobs are answered.
pub trait Sandbox: Send {
    /// Calls `method` on the plugin definition, e.g. `onExpand`. A method the plugin doesn't
    /// define is a no-op. Returns at once; `done` gets the outcome.
    fn call(&self, method: String, done: Done);

    /// Fires the plugin's timers that are now due. A sandbox fires them by itself, but it waits on
    /// a clock that stops while the computer sleeps, so the core calls this on did-wake (ADR 0004).
    fn wake(&self);
}

/// Why a job failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    /// The code threw, or the bundle doesn't parse. Holds the exception as text.
    Threw(String),
    /// The bundle has no default export.
    NoDefaultExport,
    /// The default export isn't a plugin definition (an object).
    NotAPluginDefinition,
    /// The bundle's top-level `await` was still waiting when its load job ended.
    Unsettled,
    /// The job used more than its 50 ms of CPU time and was stopped. The sandbox keeps running.
    Interrupted,
    /// The heap ran out (64 MB). The sandbox has stopped and its memory is freed.
    OutOfMemory,
    /// The sandbox stopped earlier (its load failed, or it ran out of memory) and runs nothing
    /// more. Start a new one.
    Crashed,
}

impl JobError {
    /// Whether this error stops the sandbox for good. Running out of memory does: the plugin
    /// restarts with a fresh heap rather than run on with a full one (ADR 0005).
    #[must_use]
    pub fn stops_sandbox(&self) -> bool {
        *self == Self::OutOfMemory
    }
}
