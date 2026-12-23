//! The plugin manager (spec §12.3, §13.2): composes the persisted side (the [`Registry`], the
//! [`Installer`], the [`Uninstaller`]) with the running side (the [`Lifecycle`]). It starts the
//! enabled plugins from their installed code, records a crash that disabled one, starts and stops
//! plugins as they are enabled, disabled, installed and updated, and removes an uninstalled one
//! once the lifecycle says it has stopped. Every lifecycle effect passes through it on its way to
//! the rest of the core.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use notcho_protocol::bridge::{LoadInfo, Platform, PluginIdentity};
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::manifest::Manifest;
use notcho_protocol::permission::{Permission, PermissionDecision};
use notcho_protocol::state::PublicState;
use notcho_protocol::tree::Mode;

use crate::host::{HostCall, HostNotice, Severity};
use crate::installer::{
    InstallError, Installed, Installer, PluginFiles, Uninstall, UninstallError, Uninstaller,
};
use crate::lifecycle::{Effect, Lifecycle, PluginEvent, Start};
use crate::log::{Level, Logger, Record};
use crate::network::Scope;
use crate::permissions::Permissions;
use crate::registry::{Registry, RegistryError};
use crate::sandbox::Load;
use crate::scheduler::{Scheduler, TimerId};

/// What every plugin's load info says about the host, and the notch state and display its next
/// launch starts from.
#[derive(Debug, Clone, PartialEq)]
pub struct HostContext {
    pub host_version: String,
    pub platform: Platform,
    pub features: Vec<String>,
    pub state: PublicState,
    pub display: DisplayInfo,
}

#[derive(Debug)]
pub enum ManagerError {
    Install(InstallError),
    Uninstall(UninstallError),
    Registry(RegistryError),
}

impl fmt::Display for ManagerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Install(e) => e.fmt(f),
            Self::Uninstall(e) => e.fmt(f),
            Self::Registry(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ManagerError {}

impl From<InstallError> for ManagerError {
    fn from(e: InstallError) -> Self {
        Self::Install(e)
    }
}

impl From<UninstallError> for ManagerError {
    fn from(e: UninstallError) -> Self {
        Self::Uninstall(e)
    }
}

impl From<RegistryError> for ManagerError {
    fn from(e: RegistryError) -> Self {
        Self::Registry(e)
    }
}

pub struct Manager {
    files: Arc<dyn PluginFiles>,
    registry: Registry,
    installer: Installer,
    uninstaller: Uninstaller,
    lifecycle: Lifecycle,
    context: HostContext,
    logger: Arc<dyn Logger>,
    /// Plugins being stopped that start again once stopped: updated, or enabled while unloading.
    restarting: BTreeSet<String>,
    /// The manifest each plugin last started from.
    manifests: BTreeMap<String, Manifest>,
    /// Armed for the earliest unanswered install prompt's deadline.
    prompt_timer: Option<TimerId>,
}

impl Manager {
    /// `registry` is loaded before any plugin starts; `installer` installs into `files`.
    pub fn new(
        files: Arc<dyn PluginFiles>,
        registry: Registry,
        installer: Installer,
        lifecycle: Lifecycle,
        context: HostContext,
        logger: Arc<dyn Logger>,
    ) -> Self {
        Self {
            uninstaller: Uninstaller::new(Arc::clone(&files)),
            files,
            registry,
            installer,
            lifecycle,
            context,
            logger,
            restarting: BTreeSet::new(),
            manifests: BTreeMap::new(),
            prompt_timer: None,
        }
    }

    /// Starts every enabled plugin, at launch.
    pub fn launch(&mut self, permissions: &mut Permissions, timers: &dyn Scheduler) -> Vec<Effect> {
        let enabled: Vec<String> = self.registry.enabled().map(str::to_owned).collect();
        let effects = enabled
            .iter()
            .flat_map(|id| self.start(id, timers))
            .collect();
        self.settle(effects, permissions, timers)
    }

    /// The manifest `plugin` last started from; `None` once it is uninstalled.
    pub fn manifest(&self, plugin: &str) -> Option<&Manifest> {
        self.manifests.get(plugin)
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Asks to install the package in `file` (see [`Installer::install`]); refused while its
    /// plugin is being uninstalled. [`Self::decide`] completes it; an unanswered prompt is
    /// cancelled after [`crate::installer::PROMPT_TIMEOUT`].
    pub fn install(
        &mut self,
        file: &mut dyn Read,
        permissions: &Permissions,
        now: Duration,
        timers: &dyn Scheduler,
    ) -> Result<(), InstallError> {
        let uninstaller = &self.uninstaller;
        let uninstalling = |plugin: &str| uninstaller.is_uninstalling(plugin);
        self.installer
            .install(file, permissions, &uninstalling, now)?;
        self.arm_prompt_timer(now, timers);
        Ok(())
    }

    /// Arms a timer for the earliest prompt deadline unless one is armed. Prompts all wait as
    /// long, so later ones are due later; one answered or cancelled first just finds none due.
    fn arm_prompt_timer(&mut self, now: Duration, timers: &dyn Scheduler) {
        if self.prompt_timer.is_none()
            && let Some(deadline) = self.installer.deadline()
        {
            self.prompt_timer = Some(timers.set_timeout(deadline.saturating_sub(now)));
        }
    }

    /// For what changes nothing installed: UI events, clipboard answers, did-wake. Starting and
    /// stopping go through the manager.
    pub fn lifecycle(&mut self) -> &mut Lifecycle {
        &mut self.lifecycle
    }

    /// The notch state or display changed: later launches, crash restarts included, start from it.
    pub fn set_surroundings(&mut self, state: PublicState, display: DisplayInfo) {
        self.lifecycle.set_surroundings(state, &display);
        self.context.state = state;
        self.context.display = display;
    }

    /// Enables `plugin`, or re-enables it after crashes, and starts it with fresh crash and strike
    /// counts. One still stopping starts once it has stopped.
    pub fn enable(
        &mut self,
        plugin: &str,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, ManagerError> {
        let was_enabled = self.registry.get(plugin).is_some_and(|entry| entry.enabled);
        self.registry.enable(plugin)?;
        // A disabled plugin with a sandbox is still running its `onUnload`.
        if !was_enabled && self.lifecycle.is_running(plugin) {
            self.restarting.insert(plugin.to_owned());
            return Ok(Vec::new());
        }
        let effects = self.start(plugin, timers);
        Ok(self.settle(effects, permissions, timers))
    }

    /// Disables `plugin` and stops it.
    pub fn disable(
        &mut self,
        plugin: &str,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, ManagerError> {
        self.registry.disable(plugin)?;
        self.restarting.remove(plugin);
        let effects = self.lifecycle.stop(plugin, timers);
        Ok(self.settle(effects, permissions, timers))
    }

    /// Completes the install `decision` answers and records it. A new plugin starts if it was
    /// enabled (there was room); an update of an enabled one stops it and starts the new code.
    pub fn decide(
        &mut self,
        decision: PermissionDecision,
        permissions: &mut Permissions,
        now: Duration,
        timers: &dyn Scheduler,
    ) -> Result<(Installed, Vec<Effect>), ManagerError> {
        let installed = self.installer.decide(decision, permissions, now);
        // Deciding asks the next install of the same plugin that waited, if any.
        self.arm_prompt_timer(now, timers);
        let installed = installed?;
        let id = installed.plugin.as_str();
        let enabled = self.registry.add(id, installed.granted.clone())?.enabled;
        let mut effects = Vec::new();
        if enabled {
            effects = self.lifecycle.stop(id, timers);
            if self.lifecycle.is_running(id) {
                self.restarting.insert(id.to_owned());
            } else {
                effects.extend(self.start(id, timers));
            }
        }
        let effects = self.settle(effects, permissions, timers);
        Ok((installed, effects))
    }

    /// Uninstalls `plugin`: cancels its installs still asked or waiting, stops it, then removes its
    /// code, storage, grants and registry entry. A running one is removed once it has stopped.
    pub fn uninstall(
        &mut self,
        plugin: &str,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, ManagerError> {
        self.installer.cancel(plugin);
        self.restarting.remove(plugin);
        // Not settled: a stop that finished at once means the removal below, not one to wait for.
        let effects = self.lifecycle.stop(plugin, timers);
        let running = self.lifecycle.is_running(plugin);
        if self.uninstaller.uninstall(plugin, running, permissions)? == Uninstall::Removed {
            self.forget(plugin);
        }
        Ok(effects)
    }

    /// Handles what a sandbox sent.
    pub fn on_event(
        &mut self,
        event: PluginEvent,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        let effects = self.lifecycle.on_event(event, permissions, timers);
        self.settle(effects, permissions, timers)
    }

    /// Handles `timer` if it is the install prompts', the lifecycle's or a service's it drives;
    /// `None` if it isn't.
    pub fn on_timer(
        &mut self,
        timer: TimerId,
        permissions: &mut Permissions,
        now: Duration,
        timers: &dyn Scheduler,
    ) -> Option<Vec<Effect>> {
        if self.prompt_timer == Some(timer) {
            self.prompt_timer = None;
            self.installer.expire(now);
            self.arm_prompt_timer(now, timers);
            return Some(Vec::new());
        }
        let effects = self.lifecycle.on_timer(timer, timers)?;
        Some(self.settle(effects, permissions, timers))
    }

    /// Records what the lifecycle's effects mean for the installed side, and passes them on.
    fn settle(
        &mut self,
        effects: Vec<Effect>,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        let mut settled = Vec::new();
        for effect in effects {
            match &effect {
                Effect::Crashed {
                    plugin,
                    error,
                    disabled: true,
                } => {
                    if let Err(e) = self.registry.crashed(plugin, error.clone()) {
                        self.log_error(plugin, &format!("the crash couldn't be recorded: {e}"));
                    }
                }
                Effect::Stopped(plugin) if self.uninstaller.is_uninstalling(plugin) => {
                    match self.uninstaller.unloaded(plugin, permissions) {
                        Ok(()) => self.forget(plugin),
                        Err(e) => settled.push(notice(plugin, e.to_string())),
                    }
                }
                Effect::Stopped(plugin) if self.restarting.remove(plugin) => {
                    let plugin = plugin.clone();
                    settled.push(effect);
                    let started = self.start(&plugin, timers);
                    settled.extend(self.settle(started, permissions, timers));
                    continue;
                }
                _ => {}
            }
            settled.push(effect);
        }
        settled
    }

    /// Drops an uninstalled plugin's registry entry. If that can't be saved, the next load drops
    /// it, as its code is gone.
    fn forget(&mut self, plugin: &str) {
        self.manifests.remove(plugin);
        if let Err(e) = self.registry.remove(plugin) {
            self.log_error(plugin, &format!("the uninstall couldn't be recorded: {e}"));
        }
    }

    /// Starts `plugin` from its installed code. Code that can't be read disables it like crashes
    /// do, so Settings shows why beside "Re-enable".
    fn start(&mut self, plugin: &str, timers: &dyn Scheduler) -> Vec<Effect> {
        match self.read(plugin) {
            Ok((start, manifest)) => {
                self.manifests.insert(plugin.to_owned(), manifest);
                self.lifecycle.start(start, timers)
            }
            Err(reason) => {
                let error = format!("its installed code couldn't be read: {reason}");
                let message = format!("{plugin} couldn't start and was disabled: {error}");
                vec![
                    notice(plugin, message),
                    Effect::Crashed {
                        plugin: plugin.to_owned(),
                        error,
                        disabled: true,
                    },
                ]
            }
        }
    }

    fn read(&self, plugin: &str) -> Result<(Start, Manifest), String> {
        let code = self
            .files
            .code(plugin)
            .map_err(|e| e.to_string())?
            .ok_or("it is missing")?;
        let (manifest, _) = Manifest::parse(&code.manifest).map_err(|e| e.to_string())?;
        let declared = manifest.permissions().to_vec();
        let store = declared
            .contains(&Permission::Storage)
            .then(|| self.files.store(plugin));
        let context = &self.context;
        let info = LoadInfo {
            plugin: PluginIdentity {
                id: plugin.to_owned(),
                version: manifest.version().to_string(),
            },
            host_version: context.host_version.clone(),
            platform: context.platform,
            features: context.features.clone(),
            generation: 0,
            storage: None,
            state: context.state,
            display: context.display.clone(),
        };
        let load = Load {
            plugin: plugin.to_owned(),
            bundle: code.bundle,
            declared,
            source_map: code.source_map,
        };
        let network = Scope {
            hosts: manifest.network_hosts().to_vec(),
            developer: false,
        };
        let start = Start {
            load,
            store,
            info,
            mode: Mode::Production,
            network,
        };
        Ok((start, manifest))
    }

    fn log_error(&self, plugin: &str, message: &str) {
        self.logger.log(&Record {
            level: Level::Error,
            plugin: Some(plugin),
            message,
            fields: &[],
        });
    }
}

fn notice(plugin: &str, message: String) -> Effect {
    Effect::Port(HostCall::Notify(HostNotice {
        severity: Severity::Error,
        plugin: Some(plugin.to_owned()),
        message,
    }))
}
