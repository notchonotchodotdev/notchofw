//! Uninstalling a plugin (spec §12.3): a running plugin is stopped first (the lifecycle gives its
//! `onUnload` at most [`UNLOAD_TIMEOUT`]); then its code and storage are deleted and its grants
//! revoked. A failed delete changes nothing, so the plugin stays installed with its grants.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use super::PluginFiles;
use crate::l10n::{self, Message};
use crate::permissions::Permissions;

/// How long a plugin's `onUnload` may run before it is stopped anyway.
pub const UNLOAD_TIMEOUT: Duration = Duration::from_secs(1);

/// What [`Uninstaller::uninstall`] needs the actor to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uninstall {
    /// The plugin is running. Stop it (the lifecycle cuts its `onUnload` off after
    /// [`UNLOAD_TIMEOUT`]); once it has stopped, call [`Uninstaller::unloaded`].
    Unload,
    /// Code, storage and grants are gone.
    Removed,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UninstallError {
    /// The files couldn't be deleted (locked, say); the plugin and its grants are as they were.
    Remove { plugin: String, reason: String },
    /// No uninstall of this plugin waits for it to stop.
    NotUninstalling(String),
}

impl UninstallError {
    /// What went wrong, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::Remove { plugin, reason } => Message::new("uninstall-remove")
                .arg("plugin", plugin.as_str())
                .arg("error", reason.as_str()),
            Self::NotUninstalling(plugin) => {
                Message::new("uninstall-not-uninstalling").arg("plugin", plugin.as_str())
            }
        }
    }
}

impl fmt::Display for UninstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for UninstallError {}

/// Runs uninstalls; the actor tells it which plugins are running and when one has stopped.
pub struct Uninstaller {
    files: Arc<dyn PluginFiles>,
    /// Plugins being stopped before they are removed.
    unloading: BTreeSet<String>,
}

impl Uninstaller {
    pub fn new(files: Arc<dyn PluginFiles>) -> Self {
        Self {
            files,
            unloading: BTreeSet::new(),
        }
    }

    /// Uninstalls `plugin`, at once unless it is `running`. Asking again while it is being
    /// stopped waits for the same stop.
    pub fn uninstall(
        &mut self,
        plugin: &str,
        running: bool,
        permissions: &mut Permissions,
    ) -> Result<Uninstall, UninstallError> {
        if running || self.is_uninstalling(plugin) {
            self.unloading.insert(plugin.to_owned());
            return Ok(Uninstall::Unload);
        }
        self.remove(plugin, permissions)?;
        Ok(Uninstall::Removed)
    }

    /// Whether `plugin` is being stopped to be uninstalled.
    pub fn is_uninstalling(&self, plugin: &str) -> bool {
        self.unloading.contains(plugin)
    }

    /// `plugin` stopped (its `onUnload` answered, threw or was cut off): removes it.
    pub fn unloaded(
        &mut self,
        plugin: &str,
        permissions: &mut Permissions,
    ) -> Result<(), UninstallError> {
        if !self.unloading.remove(plugin) {
            return Err(UninstallError::NotUninstalling(plugin.to_owned()));
        }
        self.remove(plugin, permissions)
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
