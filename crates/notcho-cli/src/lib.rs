//! The native `notcho`'s commands (spec §18), behind ports so they run on fakes: the developer's
//! signing key in a [`Keychain`], the environment and randomness. `main.rs` wires the real ones.

mod backup;
mod keychain;
mod os;

use std::fmt::{self, Write as _};

use notcho_core::package::{Package, PackageError, read_package_file_and_signature};
use notcho_core::signature::{self, DeveloperKey, PublicKey};
use notcho_protocol::manifest::Manifest;

pub use backup::{export, import};
pub use keychain::MemoryKeychain;
pub use os::{OsKeychain, os_random};

/// The environment variable holding an exported key, which signs instead of the keychain's (CI).
pub const KEY_VAR: &str = "NOTCHO_SIGNING_KEY";
/// The environment variable holding the passphrase of an exported key.
pub const PASSPHRASE_VAR: &str = "NOTCHO_SIGNING_PASSPHRASE";

/// The usage line for a wrong command line.
pub const USAGE: &str = "notcho: the native notcho is run by @notcho/cli; commands: --version, test-host, verify-package <file>, app-info <file>, sign-package <file>, keys new|show|export <file>";

/// Exit code 3 of `sign-package`: there is no key to sign with.
pub const NO_KEY: u8 = 3;

/// Exit code 4 of `sign-package`: the keychain couldn't be reached, so a key in it can't sign.
pub const NO_KEYCHAIN: u8 = 4;

/// Why the keychain's key couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeychainError {
    /// No credential store answered (Linux without a running or unlocked Secret Service): there
    /// may still be a key in it, so only `sign-package` goes on, and says so.
    Unreachable(String),
    /// The store answered with an error.
    Failed(String),
}

impl KeychainError {
    fn map(self, f: impl FnOnce(String) -> String) -> Self {
        match self {
            Self::Unreachable(reason) => Self::Unreachable(f(reason)),
            Self::Failed(reason) => Self::Failed(f(reason)),
        }
    }
}

impl fmt::Display for KeychainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Self::Unreachable(reason) | Self::Failed(reason)) = self;
        f.write_str(reason)
    }
}

/// Where the developer's private key is kept: the OS keychain, as its seed in base64url.
pub trait Keychain {
    /// The stored key, or `None` when there is none.
    fn load(&self) -> Result<Option<String>, KeychainError>;
    fn save(&self, secret: &str) -> Result<(), String>;
}

/// What the commands use from outside.
pub struct Ports<'a> {
    pub keychain: &'a dyn Keychain,
    pub env: &'a dyn Fn(&str) -> Option<String>,
    /// Fills a buffer with secure random bytes.
    pub random: &'a dyn Fn(&mut [u8]),
}

/// A finished command: its exit code and what it printed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    fn ok(stdout: String) -> Self {
        Self {
            stdout,
            ..Self::default()
        }
    }

    fn failed(code: u8, reason: &str) -> Self {
        Self {
            code,
            stderr: format!("notcho: {reason}\n"),
            ..Self::default()
        }
    }
}

/// Runs every command but `--version` and `test-host`, which `main` serves.
pub fn run(args: &[&str], ports: &Ports) -> Outcome {
    let done = |result: Result<String, String>| {
        result.map_or_else(|reason| Outcome::failed(1, &reason), Outcome::ok)
    };
    match args {
        ["verify-package", file] => done(verify_package(file)),
        ["app-info", file] => done(app_info(file)),
        ["sign-package", file] => match signing_key(ports) {
            Ok(Some(key)) => done(sign_package(file, &key)),
            Ok(None) => Outcome::failed(
                NO_KEY,
                "no signing key: create one with notcho keys new, or set NOTCHO_SIGNING_KEY",
            ),
            Err(KeychainError::Unreachable(reason)) => Outcome::failed(
                NO_KEYCHAIN,
                &format!("{reason}; a key in it can't sign: unlock the keychain, or set {KEY_VAR}"),
            ),
            Err(KeychainError::Failed(reason)) => Outcome::failed(1, &reason),
        },
        ["keys", "new"] => done(new_key(ports)),
        ["keys", "show"] => done(read_key(ports.keychain).and_then(|key| {
            key.map(|key| describe(&key.public()))
                .ok_or_else(|| "no key: create one with notcho keys new".to_owned())
        })),
        ["keys", "export", file] => done(export_key(file, ports)),
        _ => Outcome::failed(2, USAGE.trim_start_matches("notcho: ")),
    }
}

/// Reads `file` as the core does on install (spec §12.1, §13.6, §12.2): the archive, its
/// signature, then its manifest. Says who signed it.
fn verify_package(file: &str) -> Result<String, String> {
    let (package, signature) = read(file)?;
    let signed = signature
        .map(|bytes| signature::verify(&package, &bytes, &[]))
        .transpose()
        .map_err(|e| PackageError::from(e).to_string())?;
    Manifest::parse(&package.manifest).map_err(|e| format!("notcho.json: {e}"))?;
    Ok(match signed {
        Some(verified) => format!(
            "signed by {} ({})\n",
            verified.developer.fingerprint(),
            verified.developer
        ),
        None => "unsigned\n".to_owned(),
    })
}

/// The standalone app of the manifest in `file`, its defaults applied (spec §12.2), as JSON:
/// `notcho build --app` reads it, so the defaults have one source.
fn app_info(file: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let (manifest, _) = Manifest::parse(&text).map_err(|e| format!("notcho.json: {e}"))?;
    // Strings and a unit enum always serialize.
    Ok(serde_json::to_string(&manifest.app()).unwrap_or_default() + "\n")
}

/// `notcho.sig` for the package in `file`, signed by `key`.
fn sign_package(file: &str, key: &DeveloperKey) -> Result<String, String> {
    let (package, _) = read(file)?;
    let (manifest, _) =
        Manifest::parse(&package.manifest).map_err(|e| format!("notcho.json: {e}"))?;
    let version = manifest.version().to_string();
    Ok(signature::sign(&package, manifest.id(), &version, key).to_json())
}

fn read(file: &str) -> Result<(Package, Option<Vec<u8>>), String> {
    let mut reader = std::fs::File::open(file).map_err(|e| format!("{file}: {e}"))?;
    read_package_file_and_signature(&mut reader).map_err(|e| e.to_string())
}

/// The key to sign with: an exported one in [`KEY_VAR`] (CI) first, else the keychain's. An
/// unreachable keychain stays [`KeychainError::Unreachable`], so `sign-package` can say so.
fn signing_key(ports: &Ports) -> Result<Option<DeveloperKey>, KeychainError> {
    match (ports.env)(KEY_VAR).filter(|key| !key.is_empty()) {
        Some(backup) => import(&backup, &passphrase(ports).map_err(KeychainError::Failed)?)
            .map(Some)
            .map_err(|e| KeychainError::Failed(format!("{KEY_VAR}: {e}"))),
        None => stored_key(ports.keychain),
    }
}

fn stored_key(keychain: &dyn Keychain) -> Result<Option<DeveloperKey>, KeychainError> {
    let unreadable = |e: String| format!("the keychain's notcho key couldn't be read: {e}");
    keychain
        .load()
        .map_err(|e| e.map(unreadable))?
        .map(|text| {
            backup::seed(&text)
                .map(DeveloperKey::from_seed)
                .map_err(|e| KeychainError::Failed(unreadable(e)))
        })
        .transpose()
}

/// The keychain's key for `keys`: an unreachable keychain is an error too, so a key that may be
/// there is never replaced or taken for none.
fn read_key(keychain: &dyn Keychain) -> Result<Option<DeveloperKey>, String> {
    stored_key(keychain).map_err(|e| e.to_string())
}

/// Makes a key and stores it; refuses while one exists, so a key is never lost by accident.
fn new_key(ports: &Ports) -> Result<String, String> {
    if let Some(key) = read_key(ports.keychain)? {
        return Err(format!(
            "a key already exists ({}); notcho keys show prints it",
            key.public().fingerprint()
        ));
    }
    let mut seed = [0; 32];
    (ports.random)(&mut seed);
    let key = DeveloperKey::from_seed(seed);
    ports
        .keychain
        .save(&backup::encode(&seed))
        .map_err(|e| format!("the key couldn't be stored in the keychain: {e}"))?;
    Ok(describe(&key.public()))
}

/// Writes the keychain's key to `file`, encrypted with [`PASSPHRASE_VAR`]; never over a file.
fn export_key(file: &str, ports: &Ports) -> Result<String, String> {
    let key = read_key(ports.keychain)?
        .ok_or_else(|| "no key to export: create one with notcho keys new".to_owned())?;
    let passphrase = passphrase(ports)?;
    let (mut salt, mut nonce) = ([0; 16], [0; 24]);
    (ports.random)(&mut salt);
    (ports.random)(&mut nonce);
    let backup = export(&key, &passphrase, &salt, &nonce);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(file)
        .and_then(|mut f| std::io::Write::write_all(&mut f, backup.as_bytes()))
        .map_err(|e| format!("{file}: {e}"))?;
    let mut text = format!("wrote {file}, encrypted with {PASSPHRASE_VAR}\n");
    let _ = writeln!(
        text,
        "to sign in CI, set {KEY_VAR} to its contents and {PASSPHRASE_VAR} to the passphrase"
    );
    Ok(text)
}

fn passphrase(ports: &Ports) -> Result<String, String> {
    (ports.env)(PASSPHRASE_VAR)
        .filter(|passphrase| !passphrase.is_empty())
        .ok_or_else(|| format!("set {PASSPHRASE_VAR} to the key's passphrase"))
}

fn describe(key: &PublicKey) -> String {
    format!("public key: {key}\nfingerprint: {}\n", key.fingerprint())
}
