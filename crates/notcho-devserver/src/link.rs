//! The browser tab the core draws into: the host ports over the socket. Only the latest tab is
//! drawn into; a second tab takes over from the first, and gets the permission prompts still
//! open, so a prompt made while no tab was open waits for one.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use notcho_core::host::{
    ClipboardPort, HostNotice, Notifier, PermissionPrompter, Presenter, Url, UrlOpener,
};
use notcho_protocol::event::RequestId;
use notcho_protocol::frame::{RenderFrame, StateFrame};
use notcho_protocol::permission::PermissionRequest;
use notcho_protocol::wire::{
    ClipboardRead, ClipboardWrite, PROTOCOL_VERSIONS, PermissionDismiss, UrlOpen,
};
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
    /// The `permission.prompt` envelopes neither answered nor dismissed, by request id.
    prompts: BTreeMap<u64, String>,
}

impl Link {
    /// Makes `peer` the tab drawn into, closing the one before. The ticket detaches it.
    pub fn attach(&self, peer: Box<dyn Peer>) -> u64 {
        let mut current = self.current();
        current.attached += 1;
        let ticket = current.attached;
        for prompt in current.prompts.values() {
            peer.send(prompt.clone());
        }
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

    /// The tab answered the prompt for `request_id`, so a tab taking over doesn't get it.
    pub fn answered(&self, request_id: RequestId) {
        self.current().prompts.remove(&request_id.0);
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

impl ClipboardPort for Link {
    fn read_text(&self, request_id: RequestId) {
        self.send("clipboard.read", ClipboardRead { request_id });
    }

    fn write_text(&self, text: String) {
        self.send("clipboard.write", ClipboardWrite { text });
    }
}

impl UrlOpener for Link {
    fn open(&self, url: Url) {
        let url = url.as_str().to_owned();
        self.send("url.open", UrlOpen { url });
    }
}

impl PermissionPrompter for Link {
    fn prompt(&self, request: PermissionRequest) {
        let id = request.id.0;
        let text = envelope("permission.prompt", None, request);
        let mut current = self.current();
        if let Some((_, peer)) = &current.peer {
            peer.send(text.clone());
        }
        current.prompts.insert(id, text);
    }

    fn dismiss(&self, request_id: RequestId) {
        self.current().prompts.remove(&request_id.0);
        self.send("permission.dismiss", PermissionDismiss { request_id });
    }
}

impl Notifier for Link {
    fn notify(&self, notice: HostNotice) {
        self.send("host.notice", notice);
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
