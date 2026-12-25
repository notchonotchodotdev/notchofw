//! The `SettingsRepo` port (spec §3.2): the user's settings as one JSON document with a schema
//! version, migrated forward on load (spec §21). Settings are a JSON object so fields this build
//! doesn't know survive a load and save; the settings service (T-906) gives them types and
//! defaults, so an empty document means "all defaults".

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde_json::{Map, Value};

use crate::atomic::{replace, sibling};
use crate::l10n::{self, Message};

pub type Settings = Map<String, Value>;

/// Turns the settings of version `i` into version `i + 1`, where `i` is its index in the chain.
pub type Migration = fn(Settings) -> Settings;

/// The chain this build ships. Version 0 is a file without a `schemaVersion`; v1 only adds it.
pub const MIGRATIONS: &[Migration] = &[|settings| settings];

/// The version this build writes: one per migration.
pub const SCHEMA_VERSION: u64 = MIGRATIONS.len() as u64;

/// The key holding the version in the file; it never appears in [`Settings`].
const VERSION_KEY: &str = "schemaVersion";

/// What a load found. Without a warning, the settings are current and can be saved.
#[derive(Debug, Default, PartialEq)]
pub struct Loaded {
    pub settings: Settings,
    pub warning: Option<Warning>,
}

impl Loaded {
    /// The file is from a newer notcho: use these settings but don't save over them.
    pub fn read_only(&self) -> bool {
        matches!(self.warning, Some(Warning::NewerVersion(_)))
    }
}

/// Something the user should be told about; the settings still loaded.
#[derive(Debug, PartialEq)]
pub enum Warning {
    /// The settings are used as they are, and saves are refused until a newer notcho runs.
    NewerVersion(u64),
    /// The file wasn't valid settings. It was moved to `backup`, and the defaults apply.
    Corrupt { backup: PathBuf, reason: String },
}

impl Warning {
    /// What the user is told (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::NewerVersion(v) => Message::new("settings-newer")
                .arg("version", *v)
                .arg("supported", SCHEMA_VERSION),
            Self::Corrupt { backup, reason } => Message::new("settings-corrupt")
                .arg("backup", backup.display().to_string())
                .arg("error", reason.as_str()),
        }
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

#[derive(Debug)]
pub enum SettingsError {
    Io(io::Error),
    /// The file on disk is from a newer notcho; it was left untouched.
    ReadOnly(u64),
}

impl SettingsError {
    /// What went wrong, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::Io(e) => Message::new("settings-io").arg("error", e.to_string()),
            Self::ReadOnly(v) => Message::new("settings-read-only")
                .arg("version", *v)
                .arg("supported", SCHEMA_VERSION),
        }
    }
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for SettingsError {}

impl From<io::Error> for SettingsError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub trait SettingsRepo: Send + Sync {
    fn load(&self) -> Result<Loaded, SettingsError>;
    /// Replaces the stored settings, unless the stored file is from a newer notcho.
    fn save(&self, settings: &Settings) -> Result<(), SettingsError>;
}

/// In-memory fake.
#[derive(Debug, Default)]
pub struct MemorySettingsRepo(Mutex<Settings>);

impl SettingsRepo for MemorySettingsRepo {
    fn load(&self) -> Result<Loaded, SettingsError> {
        let settings = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(Loaded {
            settings: settings.clone(),
            warning: None,
        })
    }

    fn save(&self, settings: &Settings) -> Result<(), SettingsError> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = settings.clone();
        Ok(())
    }
}

/// One JSON file, `{ "schemaVersion": N, …settings }`, replaced atomically on save. A corrupt
/// file is moved to `<path>.corrupt`. Loading never writes; the migrated form lands on the next
/// save. Saves through one instance are serialised; use one instance per file.
#[derive(Debug)]
pub struct FileSettingsRepo {
    path: PathBuf,
    migrations: &'static [Migration],
    saving: Mutex<()>,
}

/// A parsed file: its version (0 when it has none) and its settings without the version key.
type Parsed = Result<(u64, Settings), String>;

impl FileSettingsRepo {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self::with_migrations(path, MIGRATIONS)
    }

    pub fn with_migrations(path: impl Into<PathBuf>, migrations: &'static [Migration]) -> Self {
        Self {
            path: path.into(),
            migrations,
            saving: Mutex::new(()),
        }
    }

    fn current(&self) -> u64 {
        self.migrations.len() as u64
    }

    /// The file, parsed; `None` if there isn't one.
    fn read(&self) -> io::Result<Option<Parsed>> {
        let bytes = match fs::read(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            read => read?,
        };
        Ok(Some(match serde_json::from_slice(&bytes) {
            Err(e) => Err(e.to_string()),
            Ok(Value::Object(mut settings)) => match settings.remove(VERSION_KEY) {
                None => Ok((0, settings)),
                Some(v) => v
                    .as_u64()
                    .map(|version| (version, settings))
                    .ok_or_else(|| format!("{VERSION_KEY} {v} is not a version")),
            },
            Ok(_) => Err("not a JSON object".to_owned()),
        }))
    }
}

impl SettingsRepo for FileSettingsRepo {
    fn load(&self) -> Result<Loaded, SettingsError> {
        let warning = match self.read()? {
            None => None,
            Some(Ok((version, settings))) if version > self.current() => {
                return Ok(Loaded {
                    settings,
                    warning: Some(Warning::NewerVersion(version)),
                });
            }
            Some(Ok((version, settings))) => {
                let pending = self.migrations.iter().skip(version as usize);
                return Ok(Loaded {
                    settings: pending.fold(settings, |settings, migrate| migrate(settings)),
                    warning: None,
                });
            }
            Some(Err(reason)) => {
                let backup = sibling(&self.path, ".corrupt");
                fs::rename(&self.path, &backup)?;
                Some(Warning::Corrupt { backup, reason })
            }
        };
        Ok(Loaded {
            settings: Settings::new(),
            warning,
        })
    }

    fn save(&self, settings: &Settings) -> Result<(), SettingsError> {
        let mut file = settings.clone();
        file.insert(VERSION_KEY.to_owned(), self.current().into());
        let bytes = serde_json::to_vec(&file).expect("string keys and JSON values serialise");
        let _serial = self.saving.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(Ok((version, _))) = self.read()?
            && version > self.current()
        {
            return Err(SettingsError::ReadOnly(version));
        }
        replace(&self.path, &bytes, |file, bytes| file.write_all(bytes))?;
        Ok(())
    }
}
