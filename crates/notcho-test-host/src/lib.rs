//! notcho-test-host — the host `@notcho/test` drives (spec §5, §14.2, §17): plugins run in the
//! real sandbox, on a virtual clock, and the test talks to it in §14.2 envelopes, one JSON message
//! per line, over a byte stream (stdio in the binary).
//!
//! Every message with an `id` is a request. The session answers it with an envelope of the same
//! `type` and `id` once every plugin it reached has settled, or with an `error` naming it, and
//! reads no further message until then, so a test sees each action's whole effect before its next.

mod out;
mod session;

use std::io::{BufRead, Write};
use std::sync::Arc;

use notcho_core::clock::Clock;
use notcho_core::log::Logger;
use notcho_protocol::wire::WireError;
use notcho_sandbox::ScriptEngine;

/// Serves one connection until `input` ends: `Ok` then, or the error that closed it.
///
/// `engine` gets the logger that turns plugins' `console` output into `plugin.log` messages.
/// What the session itself logs (ignored messages, events no plugin handles) goes to `log`.
/// `clock` times user gestures; it must be the clock the engine's timers run on.
pub fn serve(
    input: impl BufRead + Send + 'static,
    output: impl Write,
    log: impl Write,
    clock: Arc<dyn Clock>,
    engine: impl FnOnce(Arc<dyn Logger>) -> Box<dyn ScriptEngine>,
) -> Result<(), WireError> {
    session::Session::run(input, output, log, clock, engine)
}
