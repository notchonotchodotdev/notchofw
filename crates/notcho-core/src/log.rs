//! `Logger` port (spec §3.2): core and plugin logs (`console.*`, `plugin.log`), filtered by level.

use std::sync::{Mutex, PoisonError};

mod file;

pub use file::{FileLogger, KEPT, MAX_FILE_BYTES, PLUGIN_BUDGET};

/// The level `plugin.log` carries, so core and wire agree.
pub use notcho_protocol::wire::LogLevel as Level;

/// One log entry; `plugin` is `None` for the core's own logs.
#[derive(Debug, Clone, Copy)]
pub struct Record<'a> {
    pub level: Level,
    pub plugin: Option<&'a str>,
    pub message: &'a str,
    pub fields: &'a [(&'a str, &'a str)],
}

/// Writes records at or above its minimum level and drops the rest.
pub trait Logger: Send + Sync {
    fn log(&self, record: &Record<'_>);
}

/// Real adapter: emits each record as a `tracing` event.
#[derive(Debug)]
pub struct TracingLogger {
    min: Level,
}

impl TracingLogger {
    #[must_use]
    pub const fn new(min: Level) -> Self {
        Self { min }
    }
}

impl Logger for TracingLogger {
    fn log(&self, r: &Record<'_>) {
        if r.level < self.min {
            return;
        }
        // `tracing` needs a constant level per call site.
        match r.level {
            Level::Debug => tracing::debug!(plugin = r.plugin, fields = ?r.fields, "{}", r.message),
            Level::Info => tracing::info!(plugin = r.plugin, fields = ?r.fields, "{}", r.message),
            Level::Warn => tracing::warn!(plugin = r.plugin, fields = ?r.fields, "{}", r.message),
            Level::Error => tracing::error!(plugin = r.plugin, fields = ?r.fields, "{}", r.message),
        }
    }
}

/// An owned copy of a `Record`, as the capturing logger keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedRecord {
    pub level: Level,
    pub plugin: Option<String>,
    pub message: String,
    pub fields: Vec<(String, String)>,
}

/// Fake for tests: keeps every record that passes the filter.
#[derive(Debug)]
pub struct CapturingLogger {
    min: Level,
    records: Mutex<Vec<CapturedRecord>>,
}

impl CapturingLogger {
    #[must_use]
    pub const fn new(min: Level) -> Self {
        Self {
            min,
            records: Mutex::new(Vec::new()),
        }
    }

    /// Everything logged so far, oldest first.
    #[must_use]
    pub fn records(&self) -> Vec<CapturedRecord> {
        self.records
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Logger for CapturingLogger {
    fn log(&self, r: &Record<'_>) {
        if r.level < self.min {
            return;
        }
        self.records
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(CapturedRecord {
                level: r.level,
                plugin: r.plugin.map(str::to_owned),
                message: r.message.to_owned(),
                fields: r
                    .fields
                    .iter()
                    .map(|&(k, v)| (k.to_owned(), v.to_owned()))
                    .collect(),
            });
    }
}
