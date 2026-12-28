//! The plugin registry (spec §12.3, §13.2): every installed plugin, whether it is enabled, the
//! error that disabled it after repeated crashes, and its grants, kept in a [`KvStore`] across
//! restarts. At most [`MAX_ENABLED`] plugins are enabled. The code on disk is the truth for what
//! is installed: [`Registry::load`] drops entries whose code is gone and ignores code without one.
//! It also pins each signed plugin's developer key and keeps the revoked keys and the
//! marketplaces' version blocks and their lifts (ADR 0031), and for paid plugins their license tokens, the
//! revoked licenses and the latest wall-clock time seen (ADR 0033).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::sync::Arc;

use notcho_protocol::permission::Permission;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog::{Block, Unblock};
use crate::installer::PluginFiles;
use crate::kv::{Entries, KvError, KvStore};
use crate::l10n::{self, Message};
use crate::license::LicenseRevocation;
use crate::log::{Level, Logger, Record};
use crate::permissions::{Permissions, PermissionsChanged};
use crate::signature::{PublicKey, Revocation};
use crate::trust::Pins;

/// How many plugins can be enabled at once.
pub const MAX_ENABLED: usize = 32;
/// The store's keys for what isn't a plugin's entry: no plugin id starts with `#`.
const REVOCATIONS: &str = "#revocations";
const BLOCKS: &str = "#blocks";
const UNBLOCKS: &str = "#unblocks";
const LICENSE_REVOCATIONS: &str = "#license-revocations";
const SEEN: &str = "#seen";
const DAY: u64 = 24 * 60 * 60;

/// What the registry keeps beside the entries.
#[derive(Debug, Clone, Default)]
struct Kept {
    revocations: Vec<Revocation>,
    blocks: Vec<Block>,
    unblocks: Vec<Unblock>,
    license_revocations: Vec<LicenseRevocation>,
    /// The latest wall-clock time seen, in seconds since 1970 (UTC).
    seen: u64,
}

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
    /// The license token of a paid plugin, as the marketplace sent it (ADR 0033).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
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
    /// A block of this plugin's versions that no marketplace signed.
    Block(String),
    /// A lift of a block of this plugin that no marketplace signed.
    Unblock(String),
    /// A revocation of this license that no license key signed.
    LicenseRevocation(String),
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
            Self::Block(plugin) => Message::new("registry-block").arg("plugin", plugin.as_str()),
            Self::Unblock(plugin) => {
                Message::new("registry-unblock").arg("plugin", plugin.as_str())
            }
            Self::LicenseRevocation(id) => {
                Message::new("registry-license-revocation").arg("license", id.as_str())
            }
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
    kept: Kept,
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
        let mut kept = Kept::default();
        for (plugin, mut value) in stored {
            match plugin.as_str() {
                REVOCATIONS => {
                    kept.revocations = read_kept(value, "revocations", logger, &mut changed);
                    continue;
                }
                BLOCKS => {
                    kept.blocks = read_kept(value, "blocks", logger, &mut changed);
                    continue;
                }
                UNBLOCKS => {
                    kept.unblocks = read_kept(value, "unblocks", logger, &mut changed);
                    continue;
                }
                LICENSE_REVOCATIONS => {
                    let what = "license revocations";
                    kept.license_revocations = read_kept(value, what, logger, &mut changed);
                    continue;
                }
                SEEN => {
                    kept.seen = read_kept(value, "seen time", logger, &mut changed);
                    continue;
                }
                _ => {}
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
            kept,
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
            license: None,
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
            blocks: self.kept.blocks.clone(),
        }
    }

    /// The keys revoked so far.
    #[must_use]
    pub fn revoked(&self) -> Vec<PublicKey> {
        self.kept
            .revocations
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
        let mut kept = self.kept.clone();
        kept.revocations.push(revocation);
        self.save_with(self.entries.clone(), kept)?;
        Ok(true)
    }

    /// The marketplaces' version blocks kept so far.
    #[must_use]
    pub fn blocks(&self) -> &[Block] {
        &self.kept.blocks
    }

    /// Keeps `block` if one of `marketplaces` signed it; from then on the versions it names don't
    /// install. Whether it is new: the same block again, or one a kept unblock lifted, changes
    /// nothing.
    pub fn block(
        &mut self,
        block: Block,
        marketplaces: &[PublicKey],
    ) -> Result<bool, RegistryError> {
        if !marketplaces.iter().any(|key| block.verify_by(key)) {
            return Err(RegistryError::Block(block.plugin));
        }
        if self.kept.blocks.contains(&block) || self.kept.unblocks.iter().any(|u| u.names(&block)) {
            return Ok(false);
        }
        let mut kept = self.kept.clone();
        kept.blocks.push(block);
        self.save_with(self.entries.clone(), kept)?;
        Ok(true)
    }

    /// The marketplaces' lifts of blocks kept so far.
    #[must_use]
    pub fn unblocks(&self) -> &[Unblock] {
        &self.kept.unblocks
    }

    /// Keeps `unblock` if one of `marketplaces` signed it and drops the block it names: from then
    /// on that block is never kept again, so a replayed older list can't bring it back. Whether
    /// it is new: the same unblock again changes nothing. Kept for good (NOT-542): a block doesn't
    /// expire, so no time comes after which a replay can't bring it back.
    pub fn unblock(
        &mut self,
        unblock: Unblock,
        marketplaces: &[PublicKey],
    ) -> Result<bool, RegistryError> {
        if !marketplaces.iter().any(|key| unblock.verify_by(key)) {
            return Err(RegistryError::Unblock(unblock.plugin));
        }
        if self.kept.unblocks.contains(&unblock) {
            return Ok(false);
        }
        let mut kept = self.kept.clone();
        kept.blocks.retain(|block| !unblock.names(block));
        kept.unblocks.push(unblock);
        self.save_with(self.entries.clone(), kept)?;
        Ok(true)
    }

    /// The ids of the licenses revoked so far.
    #[must_use]
    pub fn revoked_licenses(&self) -> Vec<String> {
        (self.kept.license_revocations.iter())
            .map(|revocation| revocation.license.clone())
            .collect()
    }

    /// Keeps `revocation` if one of the license `keys` signed it; from then on the license it
    /// names doesn't count. Whether it is new: a license already revoked changes nothing.
    pub fn revoke_license(
        &mut self,
        revocation: LicenseRevocation,
        keys: &[PublicKey],
    ) -> Result<bool, RegistryError> {
        if !keys.iter().any(|key| revocation.verify_by(key)) {
            return Err(RegistryError::LicenseRevocation(revocation.license));
        }
        if self.revoked_licenses().contains(&revocation.license) {
            return Ok(false);
        }
        let mut kept = self.kept.clone();
        kept.license_revocations.push(revocation);
        self.save_with(self.entries.clone(), kept)?;
        Ok(true)
    }

    /// Keeps each of `revocations` that one of the license `keys` signed and isn't kept yet, with
    /// one save (a list's, NOT-545); the rest are dropped. Whether any is new.
    pub fn revoke_licenses(
        &mut self,
        revocations: Vec<LicenseRevocation>,
        keys: &[PublicKey],
    ) -> Result<bool, RegistryError> {
        let mut kept = self.kept.clone();
        let mut ids: BTreeSet<String> = self.revoked_licenses().into_iter().collect();
        for revocation in revocations {
            if keys.iter().any(|key| revocation.verify_by(key))
                && ids.insert(revocation.license.clone())
            {
                kept.license_revocations.push(revocation);
            }
        }
        if kept.license_revocations.len() == self.kept.license_revocations.len() {
            return Ok(false);
        }
        self.save_with(self.entries.clone(), kept)?;
        Ok(true)
    }

    /// The latest wall-clock time seen, in seconds since 1970 (UTC).
    #[must_use]
    pub fn seen(&self) -> u64 {
        self.kept.seen
    }

    /// Records that the wall clock read `now` (seconds since 1970, UTC), if that is later than
    /// any time seen, and returns the latest: licenses are checked against it, so winding the
    /// clock back doesn't extend them.
    pub fn see(&mut self, now: u64) -> Result<u64, RegistryError> {
        if now > self.kept.seen {
            let mut kept = self.kept.clone();
            kept.seen = now;
            self.save_with(self.entries.clone(), kept)?;
        }
        Ok(self.kept.seen)
    }

    /// Drops a time seen more than a day past `issued`, the marketplace's signed time of a token
    /// it just sent, back to `wall`, or to `issued` if later (NOT-545): a clock that jumped ahead
    /// once would otherwise end trials and subscriptions for good, and within a day an honest
    /// clock a little fast keeps its time.
    pub fn bound_seen(&mut self, issued: u64, wall: u64) -> Result<(), RegistryError> {
        if self.kept.seen <= issued.saturating_add(DAY) {
            return Ok(());
        }
        let mut kept = self.kept.clone();
        kept.seen = wall.max(issued);
        self.save_with(self.entries.clone(), kept)
    }

    /// Stores `plugin`'s license token, or (`None`) forgets it.
    pub fn set_license(
        &mut self,
        plugin: &str,
        token: Option<String>,
    ) -> Result<(), RegistryError> {
        self.update(plugin, |entry| entry.license = token)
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
        self.save_with(entries, self.kept.clone())
    }

    fn save_with(
        &mut self,
        entries: BTreeMap<String, Entry>,
        kept: Kept,
    ) -> Result<(), RegistryError> {
        self.revision += 1;
        let mut stored: Entries = entries
            .iter()
            .map(|(plugin, entry)| {
                let value = serde_json::to_value(entry).expect("an entry serialises");
                (plugin.clone(), value)
            })
            .collect();
        let lists = [
            (REVOCATIONS, serde_json::to_value(&kept.revocations)),
            (BLOCKS, serde_json::to_value(&kept.blocks)),
            (UNBLOCKS, serde_json::to_value(&kept.unblocks)),
            (
                LICENSE_REVOCATIONS,
                serde_json::to_value(&kept.license_revocations),
            ),
            (SEEN, serde_json::to_value(kept.seen)),
        ];
        for (key, value) in lists {
            let value = value.expect("what the registry keeps serialises");
            // An empty list or no time seen isn't written.
            if value != Value::Array(Vec::new()) && value != 0 {
                stored.insert(key.to_owned(), value);
            }
        }
        self.store.flush(&stored).map_err(RegistryError::Store)?;
        self.entries = entries;
        self.kept = kept;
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

/// Reads what the registry keeps under one of its `#` keys; an unreadable one is dropped, logged
/// as `what`, and marks the registry `changed`.
fn read_kept<T: DeserializeOwned + Default>(
    value: Value,
    what: &str,
    logger: &dyn Logger,
    changed: &mut bool,
) -> T {
    serde_json::from_value(value).unwrap_or_else(|e| {
        let message = format!("unreadable {what} removed: {e}");
        log(logger, Level::Warn, None, &message);
        *changed = true;
        T::default()
    })
}

fn log(logger: &dyn Logger, level: Level, plugin: Option<&str>, message: &str) {
    logger.log(&Record {
        level,
        plugin,
        message,
        fields: &[],
    });
}
