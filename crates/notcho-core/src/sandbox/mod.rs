//! The `ScriptEngine` port (spec §3.2): one sandbox per plugin; every job answers through a callback.
//! The core owns it; `notcho-sandbox` implements it with QuickJS, and [`FakeEngine`] is the fake.

mod fake;

use std::borrow::Cow;
use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

use notcho_protocol::bridge::{HostApi, HostError, LoadInfo};
use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission;
use serde_json::Value as Json;

pub use fake::{FakeEngine, FakeJob};

/// Receives a load's outcome, once, on the sandbox's thread. The core forwards it to its inbox.
pub type Done = Box<dyn FnOnce(Result<(), JobError>) + Send>;

/// Receives a call's outcome, once, on the sandbox's thread: what the method returned, as JSON, or
/// what its promise resolved to once it settles (`null` for `undefined`).
pub type Answered = Box<dyn FnOnce(Result<Json, JobError>) + Send>;

/// Receives, once, on the sandbox's thread, the earliest deadline of the plugin's timers, in the
/// core's monotonic time; `None` when it has none armed.
pub type NextDeadline = Box<dyn FnOnce(Option<Duration>) + Send>;

/// Receives, on the sandbox's thread, every message the plugin sends the core unasked.
pub type Outbox = Box<dyn FnMut(Outbound) + Send>;

/// A message from a sandbox to the core that isn't an answer to a job.
#[derive(Debug, Clone, PartialEq)]
pub enum Outbound {
    /// A job the plugin queued for itself, such as a timer's callback, failed. The core treats it
    /// like a failed call.
    Failed(JobError),
    /// The plugin sent a render frame, `{ revision, slots }` (spec §10.1). Not yet validated.
    /// `bytes` is the length of its JSON as the sandbox measured it, so the inbox can bound a
    /// merge without serialising the frame again; once merged, an upper bound.
    Render { frame: Json, bytes: usize },
    /// The plugin called a host API (spec §11.3). Its declared permission was checked; the core
    /// checks the grant, then answers with [`Sandbox::reply`] and the same id.
    Call {
        id: RequestId,
        api: HostApi,
        args: Json,
    },
}

impl Outbound {
    /// A render of `frame`, measured here, for engines that don't measure it as they snapshot it.
    pub fn render(frame: Json) -> Self {
        let bytes = frame.to_string().len();
        Self::Render { frame, bytes }
    }
}

/// What a sandbox loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Load {
    /// The plugin's id, from its manifest. Its logs carry it.
    pub plugin: String,
    /// A single-file ES module whose default export is the plugin definition (spec §11.2).
    pub bundle: String,
    /// The permissions the manifest lists: a host call needing anything else throws at once.
    pub declared: Vec<Permission>,
    /// The bundle's source map, which development builds ship: stacks then show the plugin's own
    /// sources. A malformed one is ignored.
    pub source_map: Option<String>,
}

/// Starts plugin sandboxes. Each one runs on its own thread with its own heap (spec §5.1).
pub trait ScriptEngine: Send + Sync {
    /// Starts a sandbox and loads `load` into it. Returns at once; `loaded` gets the outcome, and
    /// `outbox` what the plugin sends from then on.
    fn start(&self, load: Load, loaded: Done, outbox: Outbox) -> Box<dyn Sandbox>;
}

/// A running plugin. Jobs run one at a time, in the order they were sent. Dropping it stops the
/// sandbox once its queued jobs are answered.
pub trait Sandbox: Send {
    /// Calls `method` on the plugin definition with `args`, e.g. `dispatch` with a UI event. A
    /// method the plugin doesn't define answers `null`. `onLoad`'s first argument also gets the
    /// bridge: `render(frame)` and `call(api, args)`. Returns at once; `answered` gets the outcome.
    fn call(&self, method: String, args: Vec<Json>, answered: Answered);

    /// Calls the plugin's `onLoad` with `info`, to which the bridge adds `render` and `call`.
    fn on_load(&self, info: &LoadInfo, answered: Answered) {
        // Every field of `LoadInfo` is JSON already (finite numbers, string keys).
        let info = serde_json::to_value(info).unwrap_or_default();
        self.call("onLoad".to_owned(), vec![info], answered);
    }

    /// Answers the host call `id`. An id the plugin isn't waiting on is ignored.
    fn reply(&self, id: RequestId, outcome: Result<Json, HostError>);

    /// Fires the plugin's timers that are now due. A sandbox fires them by itself, but it waits on
    /// a clock that stops while the computer sleeps, so the core calls this on did-wake (ADR 0004).
    fn wake(&self);

    /// Answers with the plugin's next timer deadline, once the jobs sent before have run and the
    /// timers due now have fired. A deadline not after now is a timer they armed for 0 ms. A host
    /// on a virtual clock moves time to it (the test host). A sandbox with no timers of its own
    /// keeps this default, which answers `None`.
    fn next_deadline(&self, answered: NextDeadline) {
        answered(None);
    }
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
    /// The job never ran: the plugin owes more CPU time than its 1 s bank and must earn it back
    /// first (spec §13.2). Counts as an interrupt. The sandbox keeps running.
    Refused,
    /// The heap ran out (64 MB). The sandbox has stopped and its memory is freed.
    OutOfMemory,
    /// The sandbox's own code panicked: a bug in notcho, not in the plugin. The sandbox has stopped
    /// (spec §3 rule 5). Sent once, as [`Outbound::Failed`] or a load's outcome.
    Panicked,
    /// The sandbox stopped earlier (its load failed, or it ran out of memory) and runs nothing
    /// more. Start a new one.
    Crashed,
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Threw(error) => write!(f, "{error}"),
            Self::NoDefaultExport => write!(f, "the bundle has no default export"),
            Self::NotAPluginDefinition => write!(f, "the default export isn't a plugin definition"),
            Self::Unsettled => write!(f, "the bundle's top-level await didn't settle"),
            Self::Interrupted => write!(f, "it ran over its 50 ms of CPU time"),
            Self::Refused => write!(
                f,
                "it used more than its share of CPU time and must rest before it runs again"
            ),
            Self::OutOfMemory => write!(f, "it ran out of memory"),
            Self::Panicked => write!(f, "its sandbox failed (a bug in notcho)"),
            Self::Crashed => write!(f, "its sandbox had stopped"),
        }
    }
}

impl JobError {
    /// Whether this error stops the sandbox for good, a crash: running out of memory (the plugin
    /// restarts with a fresh heap rather than run on with a full one, ADR 0005) or a panic.
    #[must_use]
    pub fn stops_sandbox(&self) -> bool {
        matches!(self, Self::OutOfMemory | Self::Panicked)
    }
}

/// How many interrupts within [`STRIKE_WINDOW`] suspend a plugin.
const STRIKES_TO_SUSPEND: usize = 3;

/// Interrupts older than this are forgotten.
const STRIKE_WINDOW: Duration = Duration::from_secs(60);

/// A plugin's CPU-limit interrupts. Three within one minute suspend it (spec §13.2).
#[derive(Debug, Default)]
pub struct Strikes(VecDeque<Duration>);

impl Strikes {
    /// Records an interrupt at `now` on the core's monotonic clock. Returns whether the plugin
    /// must now be suspended.
    pub fn record(&mut self, now: Duration) -> bool {
        self.0
            .retain(|&strike| now.saturating_sub(strike) < STRIKE_WINDOW);
        self.0.push_back(now);
        self.0.len() >= STRIKES_TO_SUSPEND
    }
}

/// The longest text a plugin gets into a log line or a notice, in bytes of UTF-8 (spec §13.2).
pub const MAX_TEXT: usize = 8 * 1024;

/// `text`, cut to [`MAX_TEXT`] bytes at a character boundary, saying how much was cut. The
/// sandbox's console lines and the core's error notices both go through it.
#[must_use]
pub fn cut(text: &str) -> Cow<'_, str> {
    if text.len() <= MAX_TEXT {
        return Cow::Borrowed(text);
    }
    let end = text.floor_char_boundary(MAX_TEXT);
    Cow::Owned(format!(
        "{}… ({} more bytes)",
        &text[..end],
        text.len() - end
    ))
}
