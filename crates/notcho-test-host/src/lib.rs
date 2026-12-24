//! notcho-test-host — the host `@notcho/test` drives (spec §5, §14.2, §17): plugins run in the
//! real sandbox, on a virtual clock, and the test talks to it in §14.2 envelopes, one JSON message
//! per line, over a byte stream (stdio in the binary).
//!
//! Every message with an `id` is a request. The session answers it with an envelope of the same
//! `type` and `id` once every plugin it reached has settled, or with an `error` naming it, and
//! reads no further message until then, so a test sees each action's whole effect before its next.

mod mocks;
mod out;
mod session;
mod watch;

use std::io::{self, BufRead, BufReader, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::log::Logger;
use notcho_protocol::wire::WireError;
use notcho_sandbox::{QuickJsEngine, ScriptEngine, ThreadCpuClock};

/// Serves one connection until `input` ends: `Ok` then, or the error that closed it.
///
/// `engine` gets the logger that turns plugins' `console` output into `plugin.log` messages, and
/// `clock`, which its timers must run on: only `test.advanceTime` moves it. What the session itself
/// logs (ignored messages, events no plugin handles) goes to `log`.
pub fn serve(
    input: impl BufRead + Send + 'static,
    output: impl Write,
    log: impl Write,
    clock: Arc<VirtualClock>,
    engine: impl FnOnce(Arc<dyn Logger>, Arc<dyn Clock>) -> Box<dyn ScriptEngine>,
) -> Result<(), WireError> {
    session::Session::run(input, output, log, clock, engine)
}

/// Serves stdin and stdout with the real sandbox, as `notcho-test-host` and `notcho test-host` run
/// it: exits 0 when stdin closes, 1 when the connection closed with an error.
pub fn serve_stdio() -> ExitCode {
    // Virtual time starts at the epoch, so every run sees the same clock until a test moves it.
    let clock = Arc::new(VirtualClock::new(UNIX_EPOCH));
    let served = serve(
        BufReader::new(io::stdin()),
        io::stdout().lock(),
        io::stderr().lock(),
        clock,
        |logger, clock| {
            Box::new(
                QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), clock).with_logger(logger),
            )
        },
    );
    ExitCode::from(u8::from(served.is_err()))
}
