//! The plugin registry (spec §12.3, §13.2): every installed plugin, whether it is enabled, the
//! error that disabled it after repeated crashes, and its grants, kept in a [`KvStore`] across
//! restarts. At most [`MAX_ENABLED`] plugins are enabled. The code on disk is the truth for what
//! is installed: [`Registry::load`] drops entries whose code is gone and ignores code without one.
//! It also pins each signed plugin's developer key and keeps the revoked keys (ADR 0031).

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::sync::Arc;

use notcho_protocol::permission::Permission;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::installer::PluginFiles;
use crate::kv::{Entries, KvError, KvStore};
use crate::l10n::{self, Message};
use crate::log::{Level, Logger, Record};
use crate::permissions::{Permissions, PermissionsChanged};
use crate::signature::{PublicKey, Revocation};
use crate::trust::Pins;

/// How many plugins can be enabled at once.
pub const MAX_ENABLED: usize = 32;
/// The store's key for the revocations: no plugin id starts with `#`.
const REVOCATIONS: &str = "#revocations";

/// One installed plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub enabled: bool,
    pub granted: Vec<Permission>,
    /// Why crashes disabled it, for Settings to show beside "Re-enable".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crashed: Option<String>,
    /// The developer key its package was signed with (`ed25519:…`); `None` if it was unsigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub developer: Option<String>,
    /// The version its update feed offered that the user declined: not offered again, nor any
    /// older one (§13.6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declined: Option<String>,
}

#[derive(Debug)]
pub enum RegistryError {
    /// Enabling another would exceed [`MAX_ENABLED`].
    TooManyEnabled,
    NotInstalled(String),
    /// The registry couldn't be read or saved; nothing changed.
    Store(KvError),
    /// The plugin folders couldn't be listed.
    Files(io::Error),
    /// A revocation signed by neither the key it revokes nor a marketplace's.
    Revocation(String),
}

impl RegistryError {
    /// What went wrong, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::TooManyEnabled => {
                Message::new("registry-too-many-enabled").arg("count", MAX_ENABLED as u64)
            }
            Self::NotInstalled(plugin) => {
                Message::new("registry-not-installed").arg("plugin", plugin.as_str())
            }
            Self::Store(e) => Message::new("registry-store").arg("error", e.message()),
            Self::Files(e) => Message::new("registry-files").arg("error", e.to_string()),
            Self::Revocation(key) => Message::new("registry-revocation").arg("key", key.as_str()),
        }
    }
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for RegistryError {}

pub struct Registry {
    store: Arc<dyn KvStore>,
    entries: BTreeMap<String, Entry>,
    revocations: Vec<Revocation>,
    revision: u64,
}

impl Registry {
    /// Reads the registry, keeps the entries whose plugin has code in `files`, and restores their
    /// grants into `permissions`. A corrupt registry (backed up by the store) starts empty.
    pub fn load(
        store: Arc<dyn KvStore>,
        files: &dyn PluginFiles,
        logger: &dyn Logger,
        permissions: &mut Permissions,
    ) -> Result<Self, RegistryError> {
        let installed = files.installed().map_err(RegistryError::Files)?;
        let stored = match store.load() {
            Err(e @ KvError::Corrupt { .. }) => {
                log(logger, Level::Error, None, &e.to_string());
                Entries::new()
            }
            loaded => loaded.map_err(RegistryError::Store)?,
        };
        let mut changed = false;
        let mut entries = BTreeMap::new();
        let mut revocations = Vec::new();
        for (plugin, mut value) in stored {
            if plugin == REVOCATIONS {
                revocations = serde_json::from_value(value).unwrap_or_else(|e| {
                    let message = format!("unreadable revocations removed: {e}");
                    log(logger, Level::Warn, None, &message);
                    changed = true;
                    Vec::new()
                });
                continue;
            }
            if !installed.contains(&plugin) {
                let message = "registry entry without installed code removed";
                log(logger, Level::Info, Some(&plugin), message);
                changed = true;
                continue;
            }
            for unknown in drop_unknown_grants(&mut value) {
                let message = format!("unknown permission {unknown} dropped from the grants");
                log(logger, Level::Warn, Some(&plugin), &message);
            }
            match serde_json::from_value::<Entry>(value) {
                Ok(entry) => _ = entries.insert(plugin, entry),
                Err(e) => {
                    let message = format!("unreadable registry entry removed: {e}");
                    log(logger, Level::Warn, Some(&plugin), &message);
                    changed = true;
                }
            }
        }
        // The store is a file anyone can edit: keep the limit whatever it says.
        for entry in entries.values_mut().filter(|e| e.enabled).skip(MAX_ENABLED) {
            entry.enabled = false;
            changed = true;
        }
        for plugin in installed.iter().filter(|p| !entries.contains_key(*p)) {
            let message = "plugin folder without a registry entry ignored";
            log(logger, Level::Warn, Some(plugin), message);
        }
        let mut registry = Self {
            store,
            entries: BTreeMap::new(),
            revocations,
            revision: 0,
        };
        if changed {
            registry.save(entries)?;
        } else {
            registry.entries = entries;
        }
        for (plugin, entry) in &registry.entries {
            permissions.set_grants(plugin, entry.granted.clone());
        }
        Ok(registry)
    }

    /// Moves at every change asked, saved or not (spec §15.6): the installed plugins can have
    /// changed only when it has, so `notcho-ffi` lists them again only then.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn get(&self, plugin: &str) -> Option<&Entry> {
        self.entries.get(plugin)
    }

    /// Every installed plugin, in id order.
    pub fn entries(&self) -> &BTreeMap<String, Entry> {
        &self.entries
    }

    /// The enabled plugins, in id order.
    pub fn enabled(&self) -> impl Iterator<Item = &str> {
        self.entries
            .iter()
            .filter(|(_, entry)| entry.enabled)
            .map(|(plugin, _)| plugin.as_str())
    }

    /// Records an install with what was `granted` (the installer has set them in [`Permissions`])
    /// and the `developer` key it was signed with, which is pinned. A new plugin is enabled if
    /// there is room, else installed disabled; an update keeps its state and replaces its grants
    /// and pin.
    pub fn add(
        &mut self,
        plugin: &str,
        granted: Vec<Permission>,
        developer: Option<String>,
    ) -> Result<&Entry, RegistryError> {
        let enabled = self.enabled().count() < MAX_ENABLED;
        let mut entries = self.entries.clone();
        let entry = entries.entry(plugin.to_owned()).or_insert(Entry {
            enabled,
            granted: Vec::new(),
            crashed: None,
            developer: None,
            declined: None,
        });
        entry.granted = granted;
        entry.developer = developer;
        self.save(entries)?;
        Ok(&self.entries[plugin])
    }

    /// What installs are checked against: every plugin's pinned key and the revoked keys.
    #[must_use]
    pub fn pins(&self) -> Pins {
        Pins {
            developers: self
                .entries
                .iter()
                .map(|(plugin, entry)| (plugin.clone(), entry.developer.clone()))
                .collect(),
            revoked: self.revoked(),
        }
    }

    /// The keys revoked so far.
    #[must_use]
    pub fn revoked(&self) -> Vec<PublicKey> {
        self.revocations
            .iter()
            .filter_map(|revocation| revocation.revoked.parse().ok())
            .collect()
    }

    /// Keeps `revocation` if the key it revokes signed it, or one of `marketplaces` did; from
    /// then on nothing that key signed installs. Whether it is new: a key already revoked
    /// changes nothing.
    pub fn revoke(
        &mut self,
        revocation: Revocation,
        marketplaces: &[PublicKey],
    ) -> Result<bool, RegistryError> {
        let invalid = || RegistryError::Revocation(revocation.revoked.clone());
        let key: PublicKey = revocation.revoked.parse().map_err(|_| invalid())?;
        let signers = std::iter::once(&key).chain(marketplaces);
        if !signers
            .into_iter()
            .any(|signer| revocation.verify_by(signer))
        {
            return Err(invalid());
        }
        if self.revoked().contains(&key) {
            return Ok(false);
        }
        let mut revocations = self.revocations.clone();
        revocations.push(revocation);
        self.save_with(self.entries.clone(), revocations)?;
        Ok(true)
    }

    /// Forgets an uninstalled plugin.
    pub fn remove(&mut self, plugin: &str) -> Result<(), RegistryError> {
        let mut entries = self.entries.clone();
        entries.remove(plugin);
        self.save(entries)
    }

    /// Enables `plugin`, or re-enables it after crashes; the lifecycle starts its counters afresh.
    pub fn enable(&mut self, plugin: &str) -> Result<(), RegistryError> {
        let was_enabled = self.entry(plugin)?.enabled;
        if !was_enabled && self.enabled().count() >= MAX_ENABLED {
            return Err(RegistryError::TooManyEnabled);
        }
        self.update(plugin, |entry| {
            entry.enabled = true;
            entry.crashed = None;
        })
    }

    pub fn disable(&mut self, plugin: &str) -> Result<(), RegistryError> {
        self.update(plugin, |entry| entry.enabled = false)
    }

    /// The user declined `version` of `plugin`, which its update feed offered.
    pub fn decline(&mut self, plugin: &str, version: String) -> Result<(), RegistryError> {
        self.update(plugin, |entry| entry.declined = Some(version))
    }

    /// Crashes disabled `plugin` with `error` (spec §13.2: 3 in 5 minutes).
    pub fn crashed(&mut self, plugin: &str, error: String) -> Result<(), RegistryError> {
        self.update(plugin, |entry| {
            entry.enabled = false;
            entry.crashed = Some(error);
        })
    }

    /// The user changed `plugin`'s grants in Settings: stores them, then applies them. The event
    /// is for the plugin, `None` when the set didn't change.
    pub fn set_grants(
        &mut self,
        plugin: &str,
        granted: Vec<Permission>,
        permissions: &mut Permissions,
    ) -> Result<Option<PermissionsChanged>, RegistryError> {
        let stored = granted.clone();
        self.update(plugin, |entry| entry.granted = stored)?;
        Ok(permissions.set_grants(plugin, granted))
    }

    fn entry(&self, plugin: &str) -> Result<&Entry, RegistryError> {
        self.entries
            .get(plugin)
            .ok_or_else(|| RegistryError::NotInstalled(plugin.to_owned()))
    }

    fn update(
        &mut self,
        plugin: &str,
        change: impl FnOnce(&mut Entry),
    ) -> Result<(), RegistryError> {
        let mut entry = self.entry(plugin)?.clone();
        change(&mut entry);
        let mut entries = self.entries.clone();
        entries.insert(plugin.to_owned(), entry);
        self.save(entries)
    }

    /// Stores `entries`, then keeps them: on error nothing changes.
    fn save(&mut self, entries: BTreeMap<String, Entry>) -> Result<(), RegistryError> {
        self.save_with(entries, self.revocations.clone())
    }

    fn save_with(
        &mut self,
        entries: BTreeMap<String, Entry>,
        revocations: Vec<Revocation>,
    ) -> Result<(), RegistryError> {
        self.revision += 1;
        let mut stored: Entries = entries
            .iter()
            .map(|(plugin, entry)| {
                let value = serde_json::to_value(entry).expect("an entry serialises");
                (plugin.clone(), value)
            })
            .collect();
        if !revocations.is_empty() {
            let value = serde_json::to_value(&revocations).expect("revocations serialise");
            stored.insert(REVOCATIONS.to_owned(), value);
        }
        self.store.flush(&stored).map_err(RegistryError::Store)?;
        self.entries = entries;
        self.revocations = revocations;
        Ok(())
    }
}

/// Takes out of a stored entry's grants what this build doesn't know as a permission (one a newer
/// notcho added, say), so the rest of the entry still reads; returns what it took. The store keeps
/// them until the entry is next saved.
fn drop_unknown_grants(entry: &mut Value) -> Vec<Value> {
    let Some(granted) = entry.get_mut("granted").and_then(Value::as_array_mut) else {
        return Vec::new();
    };
    let (known, unknown) = granted
        .drain(..)
        .partition(|grant| Permission::deserialize(grant).is_ok());
    *granted = known;
    unknown
}

fn log(logger: &dyn Logger, level: Level, plugin: Option<&str>, message: &str) {
    logger.log(&Record {
        level,
        plugin,
        message,
        fields: &[],
    });
}
