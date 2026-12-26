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
        ["verify-package", file] => finish(verify_package(file)),
        ["app-info", file] => finish(app_info(file).map(|json| println!("{json}"))),
        _ => {
            eprintln!(
                "notcho: the native notcho is run by @notcho/cli; commands: --version, test-host, verify-package <file>, app-info <file>"
            );
            ExitCode::from(2)
        }
    }
}

fn finish(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("notcho: {reason}");
            ExitCode::FAILURE
        }
    }
}

/// The standalone app of the manifest in `file`, its defaults applied (spec §12.2), as JSON:
/// `notcho build --app` reads it, so the defaults have one source.
fn app_info(file: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let (manifest, _) = notcho_protocol::manifest::Manifest::parse(&text)
        .map_err(|e| format!("notcho.json: {e}"))?;
    // Strings and a unit enum always serialize.
    Ok(serde_json::to_string(&manifest.app()).unwrap_or_default())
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
