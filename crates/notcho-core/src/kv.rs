//! The `KvStore` port (spec §3.2): one plugin's storage snapshot (spec §11.5), loaded whole and
//! flushed whole. `FileKvStore` writes atomically; `MemoryKvStore` is the fake for tests.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde_json::Value;

pub use crate::atomic::Writer;
use crate::atomic::{replace, sibling};
use crate::l10n::{self, Message};

/// The file format's version (spec §21): `{ "schemaVersion": 1, "entries": { … } }`.
pub const SCHEMA_VERSION: u64 = 1;

/// A plugin's whole store: key to JSON value, in key order.
pub type Entries = BTreeMap<String, Value>;

#[derive(Debug)]
pub enum KvError {
    Io(io::Error),
    /// The file is from a newer notcho. It is left untouched; don't flush over it.
    UnsupportedVersion(u64),
    /// The file wasn't a valid store. It was moved to `backup`, so the store is now empty.
    Corrupt {
        backup: PathBuf,
        reason: String,
    },
}

impl KvError {
    /// What went wrong, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::Io(e) => Message::new("store-io").arg("error", e.to_string()),
            Self::UnsupportedVersion(v) => Message::new("store-newer")
                .arg("version", *v)
                .arg("supported", SCHEMA_VERSION),
            Self::Corrupt { backup, reason } => Message::new("store-corrupt")
                .arg("backup", backup.display().to_string())
                .arg("error", reason.as_str()),
        }
    }
}

impl fmt::Display for KvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for KvError {}

impl From<io::Error> for KvError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub trait KvStore: Send + Sync {
    /// The stored snapshot; empty if nothing was flushed yet.
    fn load(&self) -> Result<Entries, KvError>;
    /// Replaces the stored snapshot with `entries`: all of it or, on error, none of it.
    fn flush(&self, entries: &Entries) -> Result<(), KvError>;
}

/// In-memory fake.
#[derive(Debug, Default)]
pub struct MemoryKvStore(Mutex<Entries>);

impl KvStore for MemoryKvStore {
    fn load(&self) -> Result<Entries, KvError> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }

    fn flush(&self, entries: &Entries) -> Result<(), KvError> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = entries.clone();
        Ok(())
    }
}

/// One JSON file. A flush writes `<path>.tmp` in the same directory, fsyncs it and renames it over
/// `<path>`, so a crash leaves the old or the new snapshot, never a mix. A corrupt file is moved
/// to `<path>.corrupt`. Flushes through one instance are serialised; use one instance per file.
#[derive(Debug)]
pub struct FileKvStore {
    path: PathBuf,
    write: Writer,
    flushing: Mutex<()>,
}

impl FileKvStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self::with_writer(path, |file, bytes| file.write_all(bytes))
    }

    pub fn with_writer(path: impl Into<PathBuf>, write: Writer) -> Self {
        Self {
            path: path.into(),
            write,
            flushing: Mutex::new(()),
        }
    }
}

impl KvStore for FileKvStore {
    fn load(&self) -> Result<Entries, KvError> {
        let bytes = match fs::read(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Entries::new()),
            read => read?,
        };
        let reason = match serde_json::from_slice::<Value>(&bytes) {
            Err(e) => e.to_string(),
            Ok(mut file) => match file["schemaVersion"].as_u64() {
                Some(SCHEMA_VERSION) => match serde_json::from_value(file["entries"].take()) {
                    Ok(entries) => return Ok(entries),
                    Err(e) => format!("entries: {e}"),
                },
                Some(0) | None => "no valid schemaVersion".to_owned(),
                Some(newer) => return Err(KvError::UnsupportedVersion(newer)),
            },
        };
        let backup = sibling(&self.path, ".corrupt");
        fs::rename(&self.path, &backup)?;
        Err(KvError::Corrupt { backup, reason })
    }

    fn flush(&self, entries: &Entries) -> Result<(), KvError> {
        let file = serde_json::json!({ "schemaVersion": SCHEMA_VERSION, "entries": entries });
        let bytes = serde_json::to_vec(&file).expect("string keys and JSON values serialise");
        let _serial = self.flushing.lock().unwrap_or_else(PoisonError::into_inner);
        replace(&self.path, &bytes, self.write)?;
        Ok(())
    }
}
