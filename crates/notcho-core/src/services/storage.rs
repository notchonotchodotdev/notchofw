//! The storage service (spec §11.5). The plugin's whole store is loaded before `onLoad` and handed
//! to the sandbox as a [`StorageSnapshot`]; the SDK reads it synchronously and writes through
//! with `storage.set` and `storage.delete`, which this service checks the way the SDK does (key
//! length, quota) and flushes to the [`KvStore`] after the first unsaved write, [`FLUSH_DELAY`]
//! later and one more for each [`BACKOFF_STEP_BYTES`] the store holds, and on unload.

use std::sync::Arc;
use std::time::Duration;

use notcho_protocol::bridge::{HostError, HostErrorName, StorageEntry, StorageSnapshot};
use serde_json::Value;

use crate::kv::{Entries, KvError, KvStore};
use crate::log::{Level, Logger, Record};
use crate::scheduler::{Scheduler, TimerId};

/// The most a plugin's store may hold, counted as [`StorageSnapshot::quota_bytes`] says.
pub const QUOTA_BYTES: u64 = 5 * 1024 * 1024;

/// How long after the first unsaved write the store is flushed. Later writes join that flush, so
/// a busy plugin still reaches the disk this often.
pub const FLUSH_DELAY: Duration = Duration::from_millis(250);

/// Each full step of this many stored bytes adds a [`FLUSH_DELAY`] to the flush's wait. A flush
/// rewrites and syncs the whole store on the actor's thread, so a big store flushes less often:
/// a full one every 5.25 s at most.
// shortcut: the write still blocks the actor; move it to a worker if a full store's flush shows
// up as a dropped frame.
pub const BACKOFF_STEP_BYTES: u64 = 256 * 1024;

/// The longest key, in UTF-16 code units, as JavaScript's `length` counts them.
pub const MAX_KEY_LENGTH: usize = 256;

/// One plugin's store, in memory, with its unsaved writes.
pub struct Storage {
    plugin: String,
    store: Arc<dyn KvStore>,
    logger: Arc<dyn Logger>,
    entries: Entries,
    used: u64,
    unsaved: bool,
    flush_timer: Option<TimerId>,
    /// Counts the writes, so a reader can tell the store changed without comparing it.
    revision: u64,
}

impl Storage {
    /// Loads `plugin`'s store. A corrupt one was backed up by the store and starts empty, with a
    /// warning in the plugin's log; one that can't be read (I/O, a newer schema) fails the load,
    /// so nothing is flushed over it.
    pub fn load(
        plugin: &str,
        store: Arc<dyn KvStore>,
        logger: Arc<dyn Logger>,
    ) -> Result<Self, KvError> {
        let entries = match store.load() {
            Err(corrupt @ KvError::Corrupt { .. }) => {
                log(&*logger, Level::Warn, plugin, &corrupt.to_string());
                Entries::new()
            }
            loaded => loaded?,
        };
        Ok(Self {
            plugin: plugin.to_owned(),
            used: entries.iter().map(|(k, v)| entry_bytes(k, v)).sum(),
            store,
            logger,
            entries,
            unsaved: false,
            flush_timer: None,
            revision: 0,
        })
    }

    /// The load info's `storage`.
    pub fn snapshot(&self) -> StorageSnapshot {
        StorageSnapshot {
            values: self.entries.clone().into_iter().collect(),
            quota_bytes: QUOTA_BYTES,
        }
    }

    /// How many writes the store has taken since it loaded.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Stores `entry.value` under `entry.key`, unless the key's length or the quota refuses it.
    pub fn set(&mut self, entry: StorageEntry, timers: &dyn Scheduler) -> Result<(), HostError> {
        check_key(&entry.key)?;
        let previous = self
            .entries
            .get(&entry.key)
            .map_or(0, |v| entry_bytes(&entry.key, v));
        let used = self.used - previous + entry_bytes(&entry.key, &entry.value);
        if used > QUOTA_BYTES {
            return Err(HostError {
                name: HostErrorName::StorageQuotaError,
                message: format!(
                    "storing {} would take {used} bytes, over the plugin's quota of {QUOTA_BYTES} bytes",
                    entry.key
                ),
            });
        }
        self.used = used;
        self.entries.insert(entry.key, entry.value);
        self.written(timers);
        Ok(())
    }

    /// Removes `key`; a key with no value is fine.
    pub fn delete(&mut self, key: &str, timers: &dyn Scheduler) -> Result<(), HostError> {
        check_key(key)?;
        if let Some(value) = self.entries.remove(key) {
            self.used -= entry_bytes(key, &value);
        }
        self.written(timers);
        Ok(())
    }

    /// Flushes if `timer` is this store's flush timer; returns whether it was.
    pub fn on_timer(&mut self, timer: TimerId) -> bool {
        if self.flush_timer != Some(timer) {
            return false;
        }
        self.flush_timer = None;
        self.flush();
        true
    }

    /// The plugin is unloading: flush what is unsaved now.
    pub fn unload(&mut self, timers: &dyn Scheduler) {
        if let Some(timer) = self.flush_timer.take() {
            timers.cancel(timer);
        }
        self.flush();
    }

    fn written(&mut self, timers: &dyn Scheduler) {
        self.unsaved = true;
        self.revision += 1;
        if self.flush_timer.is_none() {
            let steps = 1 + self.used / BACKOFF_STEP_BYTES;
            self.flush_timer = Some(timers.set_timeout(FLUSH_DELAY * steps as u32));
        }
    }

    /// Writes the store, retrying once. If both fail, memory keeps the values and stays unsaved,
    /// so the next write or the unload tries again.
    fn flush(&mut self) {
        if !self.unsaved {
            return;
        }
        match self
            .store
            .flush(&self.entries)
            .or_else(|_| self.store.flush(&self.entries))
        {
            Ok(()) => self.unsaved = false,
            Err(e) => log(
                &*self.logger,
                Level::Error,
                &self.plugin,
                &format!("storage not saved: {e}"),
            ),
        }
    }
}

// shortcut: serde_json writes some numbers differently from `JSON.stringify` (`1e21` against
// `1e+21`), so such an entry can count a byte or two apart from the SDK's count; switch to a
// JavaScript number formatter if that ever matters near the quota.
/// What an entry counts against the quota: the UTF-8 bytes of its key and of its value as JSON.
fn entry_bytes(key: &str, value: &Value) -> u64 {
    (key.len() + value.to_string().len()) as u64
}

fn check_key(key: &str) -> Result<(), HostError> {
    let length = key.encode_utf16().count();
    if (1..=MAX_KEY_LENGTH).contains(&length) {
        return Ok(());
    }
    Err(HostError {
        name: HostErrorName::TypeError,
        message: format!("a storage key must be 1 to {MAX_KEY_LENGTH} characters; got {length}"),
    })
}

fn log(logger: &dyn Logger, level: Level, plugin: &str, message: &str) {
    logger.log(&Record {
        level,
        plugin: Some(plugin),
        message,
        fields: &[],
    });
}
