//! The native `notcho` (spec §18): @notcho/cli runs it. Exits 2 on a wrong command line.

use std::io::{self, BufReader};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use notcho_core::clock::VirtualClock;
use notcho_sandbox::{QuickJsEngine, ThreadCpuClock};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("notcho {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("test-host") => test_host(),
        _ => {
            eprintln!(
                "notcho: the native notcho is run by @notcho/cli; commands: --version, test-host"
            );
            ExitCode::from(2)
        }
    }
}

/// `notcho test-host` (spec §17), as `notcho-test-host` runs it: exits 0 when stdin closes, 1 when
/// the connection closed with an error.
fn test_host() -> ExitCode {
    // Virtual time starts at the epoch, so every run sees the same clock until a test moves it.
    let clock = Arc::new(VirtualClock::new(UNIX_EPOCH));
    let served = notcho_test_host::serve(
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
