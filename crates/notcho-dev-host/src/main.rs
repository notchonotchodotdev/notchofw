//! `notcho-dev-host`: what `notcho dev` runs (spec §16). Prints `dev.ready`, then serves `dev.load`
//! lines from stdin until it closes; exits 2 on a wrong command line, 1 if the devserver can't
//! start or the core stops for good.

use std::io::{self, BufReader, Write};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};

use notcho_core::clock::SystemClock;
use notcho_dev_host::{Answers, DevHost, LineLogger, Network, Options, TOKEN_VAR, TabLogger};
use notcho_sandbox::{QuickJsEngine, ThreadCpuClock};

fn main() -> io::Result<ExitCode> {
    let options = match Options::parse(std::env::args().skip(1), std::env::var(TOKEN_VAR).ok()) {
        Ok(options) => options,
        Err(why) => {
            eprintln!("notcho-dev-host: {why}");
            return Ok(ExitCode::from(2));
        }
    };
    let logger = Arc::new(TabLogger::new(
        Arc::new(LineLogger::new(io::stderr())),
        Arc::new(SystemClock),
    ));
    let engine = QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), Arc::new(SystemClock))
        .with_logger(logger.clone());
    let stdout = Arc::new(Mutex::new(io::stdout()));
    let answers: Answers = Arc::new(move |line| {
        let mut stdout = stdout.lock().unwrap_or_else(PoisonError::into_inner);
        // `notcho dev` reads every answer; if it has gone, stdin closes and this process ends.
        _ = writeln!(stdout, "{line}").and_then(|()| stdout.flush());
    });
    // An error returned from `main` is printed, and the process exits 1.
    let host = DevHost::start(
        options,
        Arc::new(engine),
        network(),
        answers.clone(),
        logger,
    )?;
    answers(host.ready());
    Ok(host.serve(BufReader::new(io::stdin())))
}

/// The real network; without it (no TLS roots, say) `fetch` is refused and the rest runs.
#[cfg(not(loom))]
fn network() -> Option<Network> {
    let clients = notcho_network::PluginClients::new().ok()?;
    Some(Network {
        public: Arc::new(clients.public),
        localhost: Arc::new(clients.localhost),
    })
}

#[cfg(loom)]
fn network() -> Option<Network> {
    None
}
