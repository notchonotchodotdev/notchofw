//! The native `notcho` (spec §18): @notcho/cli runs it. Exits 2 on a wrong command line.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("notcho {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("test-host") => notcho_test_host::serve_stdio(),
        _ => {
            eprintln!(
                "notcho: the native notcho is run by @notcho/cli; commands: --version, test-host"
            );
            ExitCode::from(2)
        }
    }
}
