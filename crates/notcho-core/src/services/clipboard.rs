//! The clipboard service's reads (spec §11.3). `clipboard.readText` asks the host's
//! [`ClipboardPort`] under a request id of the core's own, so reads from different plugins never
//! collide, and resolves with the host's `ClipboardText`, or `""` when the clipboard holds no
//! text or the host hasn't answered within [`READ_TIMEOUT`]. Writes need no state; see
//! [`serve`](super::serve).
//!
//! [`ClipboardPort`]: crate::host::ClipboardPort

use std::time::Duration;

use notcho_protocol::bridge::{HostOutcome, HostReply};
use notcho_protocol::event::RequestId;
use serde_json::Value;

use crate::host::HostCall;
use crate::scheduler::{Scheduler, TimerId};

/// How long a read waits for the host.
pub const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// The reply to a plugin's call that waited on the host.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub plugin: String,
    pub reply: HostReply,
}

/// The reads waiting for the host.
#[derive(Debug, Default)]
pub struct Clipboard {
    last_request: u64,
    reads: Vec<Read>,
}

#[derive(Debug)]
struct Read {
    request: RequestId,
    timeout: TimerId,
    plugin: String,
    call: RequestId,
}

impl Clipboard {
    /// Starts `plugin`'s read for its call `call`; returns the host port call to make.
    pub fn read_text(&mut self, plugin: &str, call: RequestId, timers: &dyn Scheduler) -> HostCall {
        self.last_request += 1;
        let request = RequestId(self.last_request);
        self.reads.push(Read {
            request,
            timeout: timers.set_timeout(READ_TIMEOUT),
            plugin: plugin.to_owned(),
            call,
        });
        HostCall::ReadText(request)
    }

    /// The host's `ClipboardText`. `None` for a request that isn't waiting (timed out, unknown).
    pub fn on_text(
        &mut self,
        request: RequestId,
        text: Option<String>,
        timers: &dyn Scheduler,
    ) -> Option<Answer> {
        let read = self.take(|read| read.request == request)?;
        timers.cancel(read.timeout);
        Some(read.answer(text.unwrap_or_default()))
    }

    /// Times out the read whose timer this is; `None` if it isn't one.
    pub fn on_timer(&mut self, timer: TimerId) -> Option<Answer> {
        let read = self.take(|read| read.timeout == timer)?;
        Some(read.answer(String::new()))
    }

    fn take(&mut self, matches: impl Fn(&Read) -> bool) -> Option<Read> {
        let index = self.reads.iter().position(matches)?;
        Some(self.reads.swap_remove(index))
    }
}

impl Read {
    fn answer(self, text: String) -> Answer {
        Answer {
            plugin: self.plugin,
            reply: HostReply {
                id: self.call,
                outcome: HostOutcome::Ok(Value::String(text)),
            },
        }
    }
}
