//! Writes §14.2 envelopes, one per line.

use std::io::Write;

use notcho_protocol::wire::{PROTOCOL_VERSIONS, WireError};
use serde::Serialize;
use serde_json::{Value as Json, json};

/// The test side's end of the connection.
pub struct Out<W>(pub W);

impl<W: Write> Out<W> {
    /// Sends a `kind` message, answering request `id` if there is one.
    pub fn send(&mut self, kind: &str, id: Option<&str>, payload: impl Serialize) {
        let mut envelope = json!({
            "v": PROTOCOL_VERSIONS[0],
            "type": kind,
            "payload": serde_json::to_value(payload).unwrap_or_default(),
        });
        if let Some(id) = id {
            envelope["id"] = Json::from(id);
        }
        // A test that stopped reading has gone; the session ends when its input does.
        _ = writeln!(self.0, "{envelope}").and_then(|()| self.0.flush());
    }

    /// Sends an `error` for `error`, naming request `id` if there is one.
    pub fn error(&mut self, error: &WireError, id: Option<&str>) {
        self.send("error", None, error.payload(id.map(str::to_owned)));
    }

    /// Sends an `error` with a code of the test host's own (spec §17).
    pub fn failed(&mut self, code: &str, message: &str, id: &str) {
        let payload = json!({ "code": code, "message": message, "requestId": id });
        self.send("error", None, payload);
    }
}
