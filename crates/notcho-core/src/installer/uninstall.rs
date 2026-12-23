//! Uninstalling a plugin (spec §12.3): a running plugin gets its `onUnload`, cut off after
//! [`UNLOAD_TIMEOUT`], and is stopped; then its code and storage are deleted and its grants
//! revoked. A failed delete changes nothing, so the plugin stays installed with its grants.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use super::PluginFiles;
use crate::permissions::Permissions;

/// How long a plugin's `onUnload` may run before it is stopped anyway.
pub const UNLOAD_TIMEOUT: Duration = Duration::from_secs(1);

/// What [`Uninstaller::uninstall`] needs the actor to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uninstall {
    /// The plugin is running. Call its `onUnload`; when it answers, stop the plugin (its timers,
    /// fetches in flight and queued alerts go with it) and call [`Uninstaller::unloaded`]. At
    /// `deadline`, [`Uninstaller::expire`] removes it anyway and the actor stops it then.
    Unload { deadline: Duration },
    /// Code, storage and grants are gone.
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UninstallError {
    /// The files couldn't be deleted (locked, say); the plugin and its grants are as they were.
    Remove { plugin: String, reason: String },
    /// No uninstall of this plugin waits for its `onUnload`: a late answer.
    NotUninstalling(String),
}

impl fmt::Display for UninstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Remove { plugin, reason } => write!(
                f,
                "{plugin} couldn't be removed ({reason}); nothing was changed"
            ),
            Self::NotUninstalling(plugin) => write!(f, "{plugin} isn't being uninstalled"),
        }
    }
}

impl std::error::Error for UninstallError {}

/// Runs uninstalls; the actor tells it which plugins are running, when one unloaded, and the time.
pub struct Uninstaller {
    files: Arc<dyn PluginFiles>,
    /// Plugins whose `onUnload` runs, to the time it is cut off.
    unloading: BTreeMap<String, Duration>,
}

impl Uninstaller {
    pub fn new(files: Arc<dyn PluginFiles>) -> Self {
        Self {
            files,
            unloading: BTreeMap::new(),
        }
    }

    /// Uninstalls `plugin`, at once unless it is `running`. Asking again while its `onUnload`
    /// runs keeps the first deadline.
    pub fn uninstall(
        &mut self,
        plugin: &str,
        running: bool,
        permissions: &mut Permissions,
        now: Duration,
    ) -> Result<Uninstall, UninstallError> {
        if let Some(&deadline) = self.unloading.get(plugin) {
            return Ok(Uninstall::Unload { deadline });
        }
        if running {
            let deadline = now + UNLOAD_TIMEOUT;
            self.unloading.insert(plugin.to_owned(), deadline);
            return Ok(Uninstall::Unload { deadline });
        }
        self.remove(plugin, permissions)?;
        Ok(Uninstall::Removed)
    }

    /// `plugin`'s `onUnload` answered (or threw) and the plugin was stopped: removes it.
    pub fn unloaded(
        &mut self,
        plugin: &str,
        permissions: &mut Permissions,
    ) -> Result<(), UninstallError> {
        self.unloading
            .remove(plugin)
            .ok_or_else(|| UninstallError::NotUninstalling(plugin.to_owned()))?;
        self.remove(plugin, permissions)
    }

    /// Removes every plugin whose `onUnload` still runs at its deadline, and returns them with
    /// how each removal went. The actor stops these plugins in the same turn.
    pub fn expire(
        &mut self,
        now: Duration,
        permissions: &mut Permissions,
    ) -> Vec<(String, Result<(), UninstallError>)> {
        let due: Vec<String> = self
            .unloading
            .iter()
            .filter(|(_, deadline)| **deadline <= now)
            .map(|(plugin, _)| plugin.clone())
            .collect();
        due.into_iter()
            .map(|plugin| {
                self.unloading.remove(&plugin);
                let removed = self.remove(&plugin, permissions);
                (plugin, removed)
            })
            .collect()
    }

    /// When the next `onUnload` is cut off, for the actor to wake then.
    pub fn deadline(&self) -> Option<Duration> {
        self.unloading.values().min().copied()
    }

    fn remove(&self, plugin: &str, permissions: &mut Permissions) -> Result<(), UninstallError> {
        self.files
            .remove(plugin)
            .map_err(|e| UninstallError::Remove {
                plugin: plugin.to_owned(),
                reason: e.to_string(),
            })?;
        permissions.forget(plugin);
        Ok(())
    }
}
