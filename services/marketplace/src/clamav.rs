//! The ClamAV [`Scanner`] (ADR 0032, Decisions 11): runs `clamscan` with the file on its standard
//! input. Only the process call is here; what its answer means is
//! [`crate::adapters::clamscan_verdict`]. Without `clamscan` the scan fails, and the check leaves
//! it to the reviewer.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::adapters::clamscan_verdict;
use crate::ports::{BoxFuture, PortError, Scanner, Verdict};

pub struct ClamScan {
    /// `clamscan`, or its path.
    pub program: PathBuf,
}

impl Scanner for ClamScan {
    fn scan<'a>(&'a self, bytes: &'a [u8]) -> BoxFuture<'a, Result<Verdict, PortError>> {
        let program = self.program.clone();
        let bytes = bytes.to_vec();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || run(&program, &bytes))
                .await
                .map_err(|e| PortError(format!("clamscan: {e}")))?
        })
    }
}

fn run(program: &Path, bytes: &[u8]) -> Result<Verdict, PortError> {
    let failed = |e: std::io::Error| PortError(format!("clamscan: {e}"));
    let mut child = Command::new(program)
        .args(["--no-summary", "--stdout", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    // clamscan reads all its input before it answers, so writing it first can't deadlock.
    let mut stdin = child.stdin.take().expect("stdin is piped");
    stdin.write_all(bytes).map_err(failed)?;
    drop(stdin);
    let output = child.wait_with_output().map_err(failed)?;
    clamscan_verdict(
        output.status.code(),
        &String::from_utf8_lossy(&output.stdout),
    )
}
