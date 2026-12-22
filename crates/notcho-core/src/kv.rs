//! The `KvStore` port (spec §3.2): one plugin's storage snapshot (spec §11.5), loaded whole and
//! flushed whole. `FileKvStore` writes atomically; `MemoryKvStore` is the fake for tests.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde_json::Value;

/// A plugin's whole store: key to JSON value, in key order.
pub type Entries = BTreeMap<String, Value>;

#[derive(Debug)]
pub enum KvError {
    Io(io::Error),
    /// The file wasn't a JSON object. It was moved to `backup`, so the store is now empty.
    Corrupt {
        backup: PathBuf,
        reason: String,
    },
}

impl fmt::Display for KvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "store I/O failed: {e}"),
            Self::Corrupt { backup, reason } => write!(
                f,
                "corrupt store, backed up to {}: {reason}",
                backup.display()
            ),
        }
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

/// Writes the bytes into the temp file; the seam tests use to crash mid-write.
pub type Writer = fn(&mut File, &[u8]) -> io::Result<()>;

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

    fn sibling(&self, suffix: &str) -> PathBuf {
        let mut name = OsString::from(self.path.as_os_str());
        name.push(suffix);
        name.into()
    }
}

impl KvStore for FileKvStore {
    fn load(&self) -> Result<Entries, KvError> {
        let bytes = match fs::read(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Entries::new()),
            read => read?,
        };
        serde_json::from_slice(&bytes).or_else(|e| {
            let backup = self.sibling(".corrupt");
            fs::rename(&self.path, &backup)?;
            Err(KvError::Corrupt {
                backup,
                reason: e.to_string(),
            })
        })
    }

    fn flush(&self, entries: &Entries) -> Result<(), KvError> {
        let bytes = serde_json::to_vec(entries).expect("string keys and JSON values serialise");
        let _serial = self.flushing.lock().unwrap_or_else(PoisonError::into_inner);
        fs::create_dir_all(self.path.parent().unwrap_or(Path::new("")))?;
        let temp = self.sibling(".tmp");
        let mut file = File::create(&temp)?;
        (self.write)(&mut file, &bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &self.path)?;
        Ok(())
    }
}
