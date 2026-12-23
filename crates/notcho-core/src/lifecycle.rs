//! The plugin lifecycle (spec §13.2): starts and stops sandboxes, restarts crashed ones with
//! backoff, and routes what each plugin sends. Sandboxes answer on their own threads; their
//! answers reach the actor as [`PluginEvent`]s through its inbox.

use serde_json::Value as Json;

use crate::sandbox::{JobError, Outbound};

/// What a plugin's sandbox sent, tagged with the start it came from: one from an earlier start
/// (a sandbox since stopped or restarted) is ignored.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginEvent {
    pub plugin: String,
    pub generation: u32,
    pub sent: Sent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Sent {
    /// The bundle's load finished.
    Loaded(Result<(), JobError>),
    /// A call into the definition answered.
    Answered(Job, Result<Json, JobError>),
    /// The plugin sent this unasked.
    Outbound(Outbound),
}

/// The calls into a plugin's definition the lifecycle waits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    OnLoad,
    OnUnload,
    Dispatch,
}
