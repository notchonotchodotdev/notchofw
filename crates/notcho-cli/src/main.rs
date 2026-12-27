//! The native `notcho` (spec §18): @notcho/cli runs it. Exits 2 on a wrong command line.

use std::io::Write;
use std::process::ExitCode;

use notcho_cli::{MARKET_TOKEN, Ports, SIGNING_KEY, os_random, run};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["--version", ..] => {
            println!("notcho {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        ["test-host", ..] => notcho_test_host::serve_stdio(),
        _ => {
            let outcome = run(
                &args,
                &Ports {
                    keychain: &SIGNING_KEY,
                    token: &MARKET_TOKEN,
                    env: &|name| std::env::var(name).ok(),
                    random: &os_random,
                    now: &std::time::SystemTime::now,
                },
            );
            print!("{}", outcome.stdout);
            eprint!("{}", outcome.stderr);
            _ = std::io::stdout().flush();
            ExitCode::from(outcome.code)
        }
    }
}
