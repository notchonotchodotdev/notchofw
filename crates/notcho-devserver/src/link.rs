//! The browser tab the core draws into: the `Presenter` host port over the socket. Only the
//! latest tab is drawn into; a second tab takes over from the first.

use std::sync::{Mutex, MutexGuard, PoisonError};

use notcho_core::host::Presenter;
use notcho_protocol::frame::{RenderFrame, StateFrame};
use notcho_protocol::wire::PROTOCOL_VERSIONS;
use serde::Serialize;
use serde_json::json;

/// Why a tab is closed when another takes over.
pub const TAKEN_OVER: &str = "another tab took over";

/// One tab's connection.
pub trait Peer: Send {
    /// Queues a text message; a tab that has gone drops it.
    fn send(&self, text: String);
    /// Closes the connection, telling the tab why.
    fn close(&self, reason: &str);
}

/// The tab drawn into, if one is open.
#[derive(Default)]
pub struct Link {
    current: Mutex<Current>,
}

#[derive(Default)]
struct Current {
    peer: Option<(u64, Box<dyn Peer>)>,
    attached: u64,
}

impl Link {
    /// Makes `peer` the tab drawn into, closing the one before. The ticket detaches it.
    pub fn attach(&self, peer: Box<dyn Peer>) -> u64 {
        let mut current = self.current();
        current.attached += 1;
        let ticket = current.attached;
        if let Some((_, before)) = current.peer.replace((ticket, peer)) {
            before.close(TAKEN_OVER);
        }
        ticket
    }

    /// The tab with `ticket` went away; one that took over from it stays.
    pub fn detach(&self, ticket: u64) {
        let mut current = self.current();
        if current.peer.as_ref().is_some_and(|(t, _)| *t == ticket) {
            current.peer = None;
        }
    }

    fn send(&self, kind: &str, payload: impl Serialize) {
        if let Some((_, peer)) = &self.current().peer {
            peer.send(envelope(kind, None, payload));
        }
    }

    fn current(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Presenter for Link {
    fn apply_state(&self, frame: StateFrame) {
        self.send("state.frame", frame);
    }

    fn render(&self, frame: RenderFrame) {
        self.send("render.frame", frame);
    }
}

/// A §14.2 envelope, as text.
pub(crate) fn envelope(kind: &str, id: Option<&str>, payload: impl Serialize) -> String {
    let mut envelope = json!({
        "v": PROTOCOL_VERSIONS[0],
        "type": kind,
        // Frames and wire payloads are plain data, so they always serialize.
        "payload": serde_json::to_value(payload).unwrap_or_default(),
    });
    if let Some(id) = id {
        envelope["id"] = id.into();
    }
    envelope.to_string()
}
