//! The native `notcho` (spec §18): @notcho/cli runs it. Exits 2 on a wrong command line.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--version", ..] => {
            println!("notcho {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        ["test-host", ..] => notcho_test_host::serve_stdio(),
        ["verify-package", file] => match verify_package(file) {
            Ok(()) => ExitCode::SUCCESS,
            Err(reason) => {
                eprintln!("notcho: {reason}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!(
                "notcho: the native notcho is run by @notcho/cli; commands: --version, test-host, verify-package <file>"
            );
            ExitCode::from(2)
        }
    }
}

/// Reads `file` as the core does on install (spec §12.1, §12.2): the archive, then its manifest.
fn verify_package(file: &str) -> Result<(), String> {
    let mut reader = std::fs::File::open(file).map_err(|e| format!("{file}: {e}"))?;
    let package =
        notcho_core::package::read_package_file(&mut reader).map_err(|e| e.to_string())?;
    notcho_protocol::manifest::Manifest::parse(&package.manifest)
        .map_err(|e| format!("notcho.json: {e}"))?;
    Ok(())
}
