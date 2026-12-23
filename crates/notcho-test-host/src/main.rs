//! `notcho-test-host`: the test host on stdio (spec §17). Exits 0 when stdin closes, 1 when the
//! connection closed with an error.

use std::io::{self, BufReader};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use notcho_core::clock::VirtualClock;
use notcho_sandbox::{QuickJsEngine, ThreadCpuClock};

fn main() -> ExitCode {
    // Virtual time starts at the epoch, so every run sees the same clock until a test moves it.
    let clock = Arc::new(VirtualClock::new(UNIX_EPOCH));
    let served = notcho_test_host::serve(
        BufReader::new(io::stdin()),
        io::stdout().lock(),
        io::stderr().lock(),
        clock.clone(),
        |logger| {
            Box::new(
                QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), clock).with_logger(logger),
            )
        },
    );
    if served.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
