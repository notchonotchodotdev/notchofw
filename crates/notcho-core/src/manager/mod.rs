//! The plugin manager (spec §12.3, §13.2): composes the persisted side (the [`Registry`], the
//! [`Installer`], the [`Uninstaller`]) with the running side (the [`Lifecycle`]). It starts the
//! enabled plugins from their installed code, records a crash that disabled one, starts and stops
//! plugins as they are enabled, disabled, installed and updated, and removes an uninstalled one
//! once the lifecycle says it has stopped. In developer mode it also runs side-loaded plugins from
//! code it is handed (spec §13.4, §16), which are never installed. Every lifecycle effect passes
//! through it on its way to the rest of the core.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use notcho_protocol::bridge::{Environment, LoadInfo, Platform, PluginIdentity, Preferences};
use notcho_protocol::event::RequestId;
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::handoff::DeviceProof;
use notcho_protocol::manifest::{Manifest, Version};
use notcho_protocol::permission::{Permission, PermissionDecision};
use notcho_protocol::state::PublicState;
use notcho_protocol::tree::Mode;

use crate::catalog::{Block, RevocationList, Unblock};
use crate::feed::{FeedFile, Release, Source, check_download, newest};
use crate::host::{HostCall, HostNotice, Severity};
use crate::installer::{
    Code, InstallError, Installed, Installer, MemoryPluginFiles, PluginFiles, Uninstall,
    UninstallError, Uninstaller, check_abi, parse_for_host,
};
use crate::kv::KvStore;
use crate::l10n::{self, Arg, Message};
use crate::license::{
    self, Check, LicenseRevocation, LicenseState, Licenses, RefreshAnswer, due, latest,
    refresh_request,
};
use crate::lifecycle::{Effect, Lifecycle, PluginEvent, Start};
use crate::log::{Level, Logger, Record};
use crate::network::Scope;
use crate::package::{
    MemoryArchive, PackageError, is_asset, locale_of, read_package, read_package_file,
};
use crate::permissions::Permissions;
use crate::presentation::default_priority;
use crate::registry::{Registry, RegistryError};
use crate::sandbox::Load;
use crate::scheduler::{Scheduler, TimerId};
use crate::signature::{PublicKey, Revocation};
use crate::store::{Shelf, Store, StoreError, StoreView};
use crate::updates::{
    Answer, Arrived, CATALOG, CHECK_EVERY, CLAIM_EVERY, CLAIM_TRIES, FIRST_CHECK, LICENSES,
    REVOCATIONS, UpdateError, Updates,
};
use serde::Serialize;
use serde_json::{Map, Value as Json};
use url::Url;

/// The manifest of `plugin`'s installed code, if it can be read.
fn installed_manifest(files: &dyn PluginFiles, plugin: &str) -> Option<Manifest> {
    let manifest = files.manifest(plugin).ok()??;
    Manifest::parse(&manifest)
        .ok()
        .map(|(manifest, _)| manifest)
}

/// What every plugin's load info says about the host (its version is the installer's), and the
/// notch state and display its next launch starts from.
#[derive(Debug, Clone, PartialEq)]
pub struct HostContext {
    pub platform: Platform,
    pub environment: Environment,
    pub preferences: Preferences,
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

impl ManagerError {
    /// What went wrong, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::Install(e) => e.message(),
            Self::Uninstall(e) => e.message(),
            Self::Registry(e) => e.message(),
        }
    }
}

impl fmt::Display for ManagerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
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

/// Why a side-load, reload or unload was refused.
#[derive(Debug)]
pub enum SideLoadError {
    /// Its manifest is invalid or needs another host version, as an install would say.
    Invalid(InstallError),
    AlreadyLoaded(String),
    NotLoaded(String),
}

impl SideLoadError {
    /// Why it was refused, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::Invalid(e) => e.message(),
            Self::AlreadyLoaded(id) => {
                Message::new("side-load-already-loaded").arg("plugin", id.as_str())
            }
            Self::NotLoaded(id) => Message::new("side-load-not-loaded").arg("plugin", id.as_str()),
        }
    }
}

impl fmt::Display for SideLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&l10n::english(&self.message()))
    }
}

impl std::error::Error for SideLoadError {}

impl From<RegistryError> for ManagerError {
    fn from(e: RegistryError) -> Self {
        Self::Registry(e)
    }
}

/// An installed plugin as Settings → Plugins and the menu bar list it (spec §15.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstalledPlugin {
    pub id: String,
    /// Its manifest's; the id when its installed code can't be read.
    pub name: String,
    /// Empty when its installed code can't be read.
    pub version: String,
    pub enabled: bool,
    /// The permissions its manifest asks for.
    pub requested: Vec<Permission>,
    pub granted: Vec<Permission>,
    /// Why crashes, or code that couldn't start, disabled it: shown beside "Re-enable".
    pub error: Option<String>,
    /// The guest app it runs from (`from <app>`, spec §15.8); `None` for one installed here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Its developer's key was revoked (ADR 0031): Settings flags it and offers to uninstall it.
    pub revoked: bool,
    /// A marketplace blocked its version (ADR 0031's 2026-12-27 amendment): Settings flags it.
    pub blocked: bool,
    /// A paid plugin's license state (ADR 0033 §4), by [`LicenseState::name`]; `None` for a
    /// free plugin.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<&'static str>,
    /// The days a paid plugin's trial has left ([`LicenseState::days_left`]); `None` otherwise.
    #[serde(rename = "trialDays", skip_serializing_if = "Option::is_none")]
    pub trial_days: Option<u64>,
    /// Its license token, which a guest app hands to the app that hosts (NOT-537) only while it
    /// runs here (NOT-543); not shown.
    #[serde(skip)]
    pub token: Option<String>,
    /// A paid plugin's device key's fingerprint, shown beside its license as the buy and restore
    /// pages show it (NOT-543): this app's, or the key a guest app proved; `None` otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

/// A guest app's plugin, as the host runs it (spec §15.8, ADR 0030): the package the app sent,
/// what the user granted it there, its store (the app's entries, written back to it) and the
/// app's name.
pub struct Guest {
    pub package: Vec<u8>,
    pub granted: Vec<Permission>,
    pub store: Arc<dyn KvStore>,
    pub app: String,
    /// A paid plugin's license token, which its app holds (ADR 0033 §4, NOT-537).
    pub license: Option<String>,
    /// The device key its app proved (NOT-543), which `license` must be bound to.
    pub device: Option<PublicKey>,
    /// Has its app open the plugin's buy page, or (`true`) its restore page (`handoff.license`,
    /// NOT-540): the token is bound to the app's device key, so the app opens it and claims.
    pub open_license: Arc<dyn Fn(bool) + Send + Sync>,
}

/// A guest plugin the manager runs: how it starts, its manifest, its app's name, and whether the
/// user left it on here.
#[derive(Clone)]
struct Hosted {
    start: Start,
    manifest: Manifest,
    app: String,
    granted: Vec<Permission>,
    enabled: bool,
    /// The license token its app sent.
    license: Option<String>,
    /// The device key its app proved.
    device: Option<PublicKey>,
    open_license: Arc<dyn Fn(bool) + Send + Sync>,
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
    /// The manifest of each installed plugin's code, read at load and at each install, so
    /// listing them never reads the disk.
    installed: BTreeMap<String, Manifest>,
    /// Side-loaded plugins: started from this in place of any installed code, until unloaded.
    side_loaded: BTreeMap<String, (Start, Manifest)>,
    /// Guest apps' plugins (spec §15.8), until their app takes them back.
    guests: BTreeMap<String, Hosted>,
    /// Armed for the earliest unanswered install prompt's deadline.
    prompt_timer: Option<TimerId>,
    /// A guest app's own core (spec §15.8): it runs no plugin; the host runs its plugin.
    held: bool,
    /// The update feeds' checks (§13.6); `None` checks nothing.
    updates: Option<Updates>,
    /// The version of each plugin its feed offered, until the user answers: one declined is
    /// remembered in the registry.
    offered: BTreeMap<String, Version>,
    /// The check the user asked for, until every plugin in it is checked.
    round: Option<Round>,
    /// A standalone app's own plugin, which updates with the app, not from its feed (§15.8).
    with_app: Option<String>,
    /// How paid plugins' licenses are checked; `None` runs no paid plugin.
    licenses: Option<Licenses>,
    /// The timer of the next claim after Buy… or Restore Purchase…, and the claims left.
    claim: Option<(TimerId, u32)>,
    /// The in-app store (ADR 0032 §8).
    store: Store,
}

/// A check the user asked for (Check for Plugin Updates…): what it waits for and what it found.
#[derive(Default)]
struct Round {
    /// The plugins whose check is still running.
    waiting: BTreeSet<String>,
    /// A plugin's check failed.
    failed: bool,
    /// An update was offered.
    found: bool,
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
        let mut installer = installer;
        installer.set_languages(context.preferences.languages.clone());
        let installed = registry
            .entries()
            .keys()
            .filter_map(|id| Some((id.clone(), installed_manifest(&*files, id)?)))
            .collect();
        Self {
            uninstaller: Uninstaller::new(Arc::clone(&files)),
            installed,
            files,
            registry,
            installer,
            lifecycle,
            context,
            logger,
            restarting: BTreeSet::new(),
            manifests: BTreeMap::new(),
            side_loaded: BTreeMap::new(),
            guests: BTreeMap::new(),
            prompt_timer: None,
            held: false,
            updates: None,
            offered: BTreeMap::new(),
            round: None,
            with_app: None,
            licenses: None,
            claim: None,
            store: Store::default(),
        }
    }

    /// Checks the license of each plugin whose manifest names a marketplace (ADR 0033 §4) with
    /// `licenses`; without them no paid plugin runs.
    #[must_use]
    pub fn with_licenses(mut self, licenses: Licenses) -> Self {
        self.licenses = Some(licenses);
        self
    }

    /// What `plugin`'s license allows, for the host to show: `None` for a free plugin, one not
    /// installed or hosted, and a side-loaded one, which Developer Mode doesn't check.
    #[must_use]
    pub fn license(&self, plugin: &str) -> Option<LicenseState> {
        if self.side_loaded.contains_key(plugin) {
            return None;
        }
        let manifest = (self.guests.get(plugin).map(|guest| &guest.manifest))
            .or_else(|| self.installed.get(plugin))?;
        let token = self.token(plugin);
        self.license_state(plugin, manifest, self.license_time(), token)
    }

    /// The days `plugin`'s trial has left, for Settings.
    fn trial_days(&self, plugin: &str) -> Option<u64> {
        self.license(plugin)?.days_left(self.license_time())
    }

    /// `plugin`'s stored license token, or the one its guest app sent.
    fn token(&self, plugin: &str) -> Option<&str> {
        match self.guests.get(plugin) {
            Some(guest) => guest.license.as_deref(),
            None => self.registry.get(plugin).and_then(|e| e.license.as_deref()),
        }
    }

    /// The device key `plugin`'s token must be bound to: the one its guest app proved, else this
    /// app's (NOT-543).
    fn device(&self, plugin: &str) -> Option<PublicKey> {
        match self.guests.get(plugin) {
            Some(guest) => guest.device,
            None => (self.licenses.as_ref()).map(|licenses| licenses.device.public()),
        }
    }

    /// `plugin`'s device key's fingerprint for Settings, when it is paid (NOT-543).
    fn fingerprint(&self, plugin: &str) -> Option<String> {
        self.license(plugin)?;
        self.device(plugin).map(|device| device.fingerprint())
    }

    /// This app's proof of its device key for a host's hello `nonce`, which it sends with its
    /// plugin as a guest (NOT-543); `None` without a device key.
    #[must_use]
    pub fn device_proof(&self, nonce: &str) -> Option<DeviceProof> {
        let licenses = self.licenses.as_ref()?;
        Some(license::prove_device(&*licenses.device, nonce))
    }

    /// The installed paid plugins whose license doesn't let them run, or runs as a trial: their
    /// tokens are claimed, so paying during a trial is picked up (the server prefers the paid).
    fn unclaimed(&self) -> Vec<String> {
        let paid =
            |state: LicenseState| state.runs() && !matches!(state, LicenseState::Trial { .. });
        (self.registry.entries().keys())
            .filter(|plugin| self.license(plugin).is_some_and(|state| !paid(state)))
            .cloned()
            .collect()
    }

    /// The installed plugin whose stored token is license `id`'s.
    fn licensed(&self, id: &str) -> Option<String> {
        let ids = |token: &str| {
            let file = license::LicenseFile::parse(token.as_bytes()).ok()?;
            file.license.get("id")?.as_str().map(|of| of == id)
        };
        (self.registry.entries().iter())
            .find(|(_, entry)| entry.license.as_deref().and_then(ids) == Some(true))
            .map(|(plugin, _)| plugin.clone())
    }

    /// Asks the marketplace for fresh tokens for each stored one whose `refresh` time has come
    /// (ADR 0033 §4), and for a token for each paid plugin whose license doesn't run, signed by
    /// the device key; the answer goes to [`Self::refreshed`].
    fn refresh_licenses(&mut self) {
        let Some(licenses) = &self.licenses else {
            return;
        };
        let now = latest(self.registry.seen(), licenses.clock.wall());
        let ids: Vec<String> = (self.registry.entries().values())
            .filter_map(|entry| due(entry.license.as_deref()?, now))
            .collect();
        let plugins = self.unclaimed();
        if ids.is_empty() && plugins.is_empty() {
            return;
        }
        // Signed with the wall clock, which the server checks, not a time seen that ran ahead.
        let wall = latest(0, licenses.clock.wall());
        // Used once per device, which a per-process random hash of the time is.
        let nonce = format!("{:016x}", RandomState::new().hash_one(now));
        let request = refresh_request(&*licenses.device, &ids, &plugins, &nonce, wall);
        let body = serde_json::to_vec(&request).expect("a refresh request serialises");
        let updates = self
            .updates
            .as_mut()
            .expect("only the update checks refresh");
        if let Err(e) = updates.refresh_licenses(body) {
            self.refresh_failed(e.message());
        }
    }

    /// Applies a refresh's answer that `arrived`: each fresh token replaces the one stored for
    /// its license, unless it doesn't verify for that plugin; each license that ended loses its
    /// token, and a plugin running with it stops with a notice saying why. An answer that didn't
    /// arrive or doesn't read is logged and the tokens kept: a purchase never stops for being
    /// offline, and a subscription's `expires` holds its grace (ADR 0033 §4).
    fn refreshed(
        &mut self,
        arrived: Result<Arrived, UpdateError>,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        let answer = arrived.map_err(|e| e.message()).and_then(|arrived| {
            let (Arrived::Feed(bytes) | Arrived::Package(_, bytes)) = arrived;
            RefreshAnswer::parse(&bytes).map_err(|e| e.message())
        });
        let answer = match answer {
            Ok(answer) => answer,
            Err(error) => {
                self.refresh_failed(error);
                return Vec::new();
            }
        };
        let now = self.license_time();
        let mut effects = Vec::new();
        for token in answer.tokens {
            let id = token.license.get("id").and_then(Json::as_str);
            // A token for a license not stored is claimed by its plugin, while it lacks one.
            let claimed = (token.license.get("plugin").and_then(Json::as_str))
                .filter(|plugin| self.unclaimed().iter().any(|p| p == plugin))
                .map(str::to_owned);
            let Some(plugin) = id.and_then(|id| self.licensed(id)).or(claimed) else {
                continue;
            };
            let issued = token.license.get("issued").and_then(Json::as_u64);
            let token = token.to_json();
            let state = (self.installed.get(&plugin))
                .and_then(|manifest| self.license_state(&plugin, manifest, now, Some(&token)));
            match state {
                Some(LicenseState::Invalid(e)) => {
                    let message = format!("a refreshed license was refused: {e}");
                    self.log(Level::Warn, &plugin, &message);
                    continue;
                }
                // One that doesn't run never replaces one that does: a claimed purchase of other
                // versions leaves a trial running.
                Some(state) if !state.runs() && self.license(&plugin).is_some_and(|l| l.runs()) => {
                    continue;
                }
                // Not checked: its plugin's code doesn't read.
                None => {}
                Some(_) => self.bound_seen(&plugin, issued.unwrap_or_default()),
            }
            effects.extend(self.store_license(&plugin, Some(token), None, timers));
        }
        for ended in answer.ended {
            if let Some(plugin) = self.licensed(&ended.license) {
                let why = license::ended(&ended.reason);
                effects.extend(self.store_license(&plugin, None, Some(why), timers));
            }
        }
        self.settle(effects, permissions, timers)
    }

    /// Stores `plugin`'s `token` and checks it again, as [`Self::set_license`] does; one running
    /// that stops says `why`, when given. A token that can't be saved is logged.
    fn store_license(
        &mut self,
        plugin: &str,
        token: Option<String>,
        why: Option<Message>,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        if let Err(e) = self.registry.set_license(plugin, token) {
            let message = format!("its license couldn't be saved: {e}");
            self.log(Level::Error, plugin, &message);
            return Vec::new();
        }
        self.relicense(plugin, why, timers)
    }

    /// Bounds the time seen by a fresh token's `issued` ([`Registry::bound_seen`], NOT-545). The
    /// token verified, so `issued` is the marketplace's signed time: the time seen never drops
    /// below the marketplace's clock, and no trial or subscription runs past its end.
    fn bound_seen(&mut self, plugin: &str, issued: u64) {
        let wall = (self.licenses.as_ref()).map_or(0, |l| latest(0, l.clock.wall()));
        if let Err(e) = self.registry.bound_seen(issued, wall) {
            let message = format!("the time seen couldn't be saved: {e}");
            self.log(Level::Error, plugin, &message);
        }
    }

    fn refresh_failed(&self, error: Message) {
        let message = Message::new("licenses-refresh-failed").arg("error", error);
        self.logger.log(&Record {
            level: Level::Warn,
            plugin: None,
            message: &l10n::english(&message),
            fields: &[],
        });
    }

    /// The marketplace's page that buys `plugin` for this device, or (`restore`) the page that
    /// activates this device for a license bought before (ADR 0033 §4), for the host to open;
    /// `None` for a plugin that isn't paid, or without an `https:` marketplace or licenses. Once
    /// opened, the tokens of paid plugins that lack one are asked for every [`CLAIM_EVERY`],
    /// [`CLAIM_TRIES`] times or until none lacks one, so the token arrives once the page
    /// activated this device (NOT-537). A guest app's plugin is its app's to open (NOT-540).
    pub fn open_license(
        &mut self,
        plugin: &str,
        restore: bool,
        timers: &dyn Scheduler,
    ) -> Option<crate::host::Url> {
        self.license(plugin)?;
        if let Some(hosted) = self.guests.get(plugin) {
            (hosted.open_license)(restore);
            return None;
        }
        let device = self.licenses.as_ref()?.device.public();
        let page = if restore { "restore" } else { "buy" };
        let path = format!("{page}/{plugin}?device={device}");
        let page = self.updates.as_ref()?.market_page(&path)?;
        let page = crate::host::Url::parse(&page).ok()?;
        if let Some((armed, _)) = self.claim.take() {
            timers.cancel(armed);
        }
        self.claim = Some((timers.set_timeout(CLAIM_EVERY), CLAIM_TRIES));
        Some(page)
    }

    /// The time licenses are checked at: the later of the wall clock and the latest time seen.
    fn license_time(&self) -> u64 {
        (self.licenses.as_ref()).map_or(0, |licenses| {
            latest(self.registry.seen(), licenses.clock.wall())
        })
    }

    /// Stores `plugin`'s license `token` (`None` forgets it) and checks it again: an enabled
    /// paid plugin starts once it may run, and stops with a notice once it may not.
    pub fn set_license(
        &mut self,
        plugin: &str,
        token: Option<String>,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, ManagerError> {
        match self.guests.get_mut(plugin) {
            Some(guest) => guest.license = token,
            None => self.registry.set_license(plugin, token)?,
        }
        let effects = self.relicense(plugin, None, timers);
        Ok(self.settle(effects, permissions, timers))
    }

    /// Keeps `revocation` if one of the marketplaces' license keys signed it, and stops each
    /// running plugin whose license it revokes, with a notice (ADR 0033 §5).
    pub fn revoke_license(
        &mut self,
        revocation: LicenseRevocation,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, ManagerError> {
        if !self
            .registry
            .revoke_license(revocation, &self.license_keys())?
        {
            return Ok(Vec::new());
        }
        let effects = self.relicense_running(timers);
        Ok(self.settle(effects, permissions, timers))
    }

    /// Every marketplace's license keys.
    fn license_keys(&self) -> Vec<PublicKey> {
        (self.licenses.iter())
            .flat_map(|licenses| licenses.keys.values().flatten().copied())
            .collect()
    }

    /// Checks the license of each running plugin again: one that may no longer run stops, with
    /// a notice.
    fn relicense_running(&mut self, timers: &dyn Scheduler) -> Vec<Effect> {
        let running: Vec<String> = (self.registry.enabled())
            .chain(self.guests.keys().map(String::as_str))
            .filter(|plugin| self.lifecycle.is_running(plugin))
            .map(str::to_owned)
            .collect();
        (running.iter())
            .flat_map(|plugin| self.relicense(plugin, None, timers))
            .collect()
    }

    /// Checks an enabled installed paid plugin's license again: one running stops, with a notice
    /// saying `why` (or the license's state), once it may not run; one not running starts if it
    /// may.
    fn relicense(
        &mut self,
        plugin: &str,
        why: Option<Message>,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        let (enabled, manifest) = match self.guests.get(plugin) {
            Some(guest) => (guest.enabled, Some(&guest.manifest)),
            None => (
                self.registry.get(plugin).is_some_and(|entry| entry.enabled),
                self.installed.get(plugin),
            ),
        };
        let manifest = match manifest {
            Some(manifest) if enabled && manifest.license().is_some() => manifest.clone(),
            _ => return Vec::new(),
        };
        if !self.lifecycle.is_running(plugin) {
            return self.start(plugin, timers);
        }
        let Some(state) = self.unlicensed(plugin, &manifest) else {
            return Vec::new();
        };
        let why = why.map_or(state, |why| {
            Message::new("plugin-unlicensed")
                .arg("plugin", plugin)
                .arg("reason", why)
        });
        let mut effects = self.lifecycle.stop(plugin, timers);
        effects.push(notice_as(Severity::Warning, plugin, &why));
        effects
    }

    /// Why `plugin`, whose code has `manifest`, may not run for its license; `None` when it may.
    /// The time it is checked at is saved first, so it never goes back.
    fn unlicensed(&mut self, plugin: &str, manifest: &Manifest) -> Option<Message> {
        manifest.license()?;
        let now = self.license_time();
        if let Err(e) = self.registry.see(now) {
            let message = format!("the time seen couldn't be saved: {e}");
            self.log(Level::Error, plugin, &message);
        }
        let refusal = (self.license_state(plugin, manifest, now, self.token(plugin)))?.refusal()?;
        Some(
            Message::new("plugin-unlicensed")
                .arg("plugin", plugin)
                .arg("reason", refusal),
        )
    }

    /// What `token`, the license of `plugin` whose code has `manifest`, allows at `now`; `None`
    /// for a free plugin. A guest's token is bound to the device key its app proved.
    fn license_state(
        &self,
        plugin: &str,
        manifest: &Manifest,
        now: u64,
        token: Option<&str>,
    ) -> Option<LicenseState> {
        let marketplace = manifest.license()?;
        let Some(licenses) = &self.licenses else {
            return Some(LicenseState::Missing);
        };
        let version = manifest.version().to_string();
        let device = self.device(plugin);
        Some(LicenseState::of(
            token,
            &Check {
                plugin,
                version: &version,
                device: device.as_ref(),
                now,
                keys: licenses.keys.get(marketplace).map_or(&[], Vec::as_slice),
                revoked: &self.registry.revoked_licenses(),
            },
        ))
    }

    /// Checks installed plugins' update feeds through `updates`: a minute after launch, then
    /// daily, and on [`Self::check_updates`].
    #[must_use]
    pub fn with_updates(mut self, updates: Updates) -> Self {
        self.updates = Some(updates);
        self
    }

    /// Holds every plugin, stopping those that run, while the app is a guest (spec §15.8), or lets
    /// them run again, starting the enabled ones, once it hosts. Update checks in flight are
    /// forgotten when held: a core that isn't drawing would prompt unseen.
    pub fn hold(
        &mut self,
        held: bool,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        self.held = held;
        let mut plugins: Vec<String> = self.side_loaded.keys().cloned().collect();
        plugins.extend(self.guests.keys().cloned());
        if held {
            self.restarting.clear();
            self.round = None;
            if let Some(updates) = &mut self.updates {
                updates.forget();
            }
            self.store.forget();
            plugins.extend(self.registry.entries().keys().cloned());
            let effects = plugins
                .iter()
                .flat_map(|id| self.lifecycle.stop(id, timers))
                .collect();
            return self.settle(effects, permissions, timers);
        }
        plugins.extend(self.registry.enabled().map(str::to_owned));
        let effects = plugins
            .iter()
            .flat_map(|id| self.start(id, timers))
            .collect();
        self.settle(effects, permissions, timers)
    }

    /// Starts every enabled plugin, at launch, and arms the first update check.
    pub fn launch(&mut self, permissions: &mut Permissions, timers: &dyn Scheduler) -> Vec<Effect> {
        if let Some(updates) = &mut self.updates {
            updates.arm(FIRST_CHECK, timers);
        }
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

    /// Whether `plugin` runs side-loaded, in developer mode (§13.4).
    #[must_use]
    pub fn is_side_loaded(&self, plugin: &str) -> bool {
        self.side_loaded.contains_key(plugin)
    }

    /// Whether `plugin` is a guest app's (spec §15.8).
    #[must_use]
    pub fn is_guest(&self, plugin: &str) -> bool {
        self.guests.contains_key(plugin)
    }

    /// The guest apps' plugins, by id.
    #[must_use]
    pub fn guests(&self) -> Vec<String> {
        self.guests.keys().cloned().collect()
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Keeps `revocation` (ADR 0031) if the key it revokes, or a marketplace the installer
    /// knows, signed it: from then on nothing that key signed installs or updates, and Settings
    /// flags the plugins it signed. A marketplace's, which it makes for malware, also disables
    /// them once, with a notice each.
    pub fn revoke(
        &mut self,
        revocation: Revocation,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, ManagerError> {
        let marketplaces: Vec<_> = self.marketplaces().iter().map(|(_, key)| *key).collect();
        let revoked = revocation.revoked.clone();
        let by_marketplace = revoked.parse().is_ok_and(|key| !revocation.verify_by(&key));
        if !self.registry.revoke(revocation, &marketplaces)? || !by_marketplace {
            return Ok(Vec::new());
        }
        let withdrawn: Vec<String> = (self.registry.entries().iter())
            .filter(|(_, entry)| entry.enabled && entry.developer.as_deref() == Some(&revoked))
            .map(|(plugin, _)| plugin.clone())
            .collect();
        let messages = (
            Message::new("plugin-withdrawn"),
            Message::new("plugin-withdraw-failed"),
        );
        Ok(self.withdraw(withdrawn, &messages, permissions, timers))
    }

    /// Keeps `block` (ADR 0031's 2026-12-27 amendment) if a marketplace the installer knows signed
    /// it: from then on the versions it names don't install nor run as a guest's, and the enabled
    /// plugins installed or hosted at one of them are disabled once, with a notice each giving its
    /// reason. The developer's key stays trusted.
    pub fn block(
        &mut self,
        block: Block,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, ManagerError> {
        let marketplaces: Vec<_> = self.marketplaces().iter().map(|(_, key)| *key).collect();
        if !self.registry.block(block.clone(), &marketplaces)? {
            return Ok(Vec::new());
        }
        let withdrawn: Vec<String> = self
            .registry
            .enabled()
            .filter(|plugin| {
                (self.installed.get(*plugin))
                    .is_some_and(|m| block.covers(plugin, &m.version().to_string()))
            })
            .map(str::to_owned)
            .chain(
                (self.guests.iter())
                    .filter(|(plugin, guest)| {
                        guest.enabled && block.covers(plugin, &guest.manifest.version().to_string())
                    })
                    .map(|(plugin, _)| plugin.clone()),
            )
            .collect();
        let reason = block.reason.as_str();
        let messages = (
            Message::new("plugin-blocked").arg("reason", reason),
            Message::new("plugin-block-failed").arg("reason", reason),
        );
        Ok(self.withdraw(withdrawn, &messages, permissions, timers))
    }

    /// Keeps `unblock` if a marketplace the installer knows signed it, dropping the block it lifts:
    /// the versions that block named install again and Settings no longer flags them. A plugin
    /// the block disabled stays disabled until the user enables it. Whether it is new.
    pub fn unblock(&mut self, unblock: Unblock) -> Result<bool, ManagerError> {
        let marketplaces: Vec<_> = self.marketplaces().iter().map(|(_, key)| *key).collect();
        Ok(self.registry.unblock(unblock, &marketplaces)?)
    }

    /// Disables each of `plugins`, which a marketplace withdrew, with a warning: the first of
    /// `messages` once disabled, the second with the error when it couldn't be. What withdrew them
    /// is saved already and never tried again, so one failure stops none of the rest.
    fn withdraw(
        &mut self,
        plugins: Vec<String>,
        (disabled, failed): &(Message, Message),
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        let mut effects = Vec::new();
        for plugin in plugins {
            let message = match self.disable(&plugin, permissions, timers) {
                Ok(stopped) => {
                    effects.extend(stopped);
                    disabled.clone()
                }
                Err(e) => {
                    self.log(Level::Error, &plugin, &format!("not withdrawn: {e}"));
                    failed.clone().arg("error", e.message())
                }
            };
            effects.push(notice_as(Severity::Warning, &plugin, &message));
        }
        effects
    }

    /// The marketplaces the installer knows (ADR 0031), which a standalone app's handoff trusts
    /// as an install does.
    #[must_use]
    pub fn marketplaces(&self) -> &[(String, PublicKey)] {
        self.installer.marketplaces()
    }

    /// Whether a block the registry keeps names `plugin` at its `manifest`'s version.
    fn is_blocked(&self, plugin: &str, manifest: &Manifest) -> bool {
        let version = manifest.version().to_string();
        (self.registry.blocks().iter()).any(|block| block.covers(plugin, &version))
    }

    /// Every installed plugin, highest priority first: those in the user's `order`, in it, then
    /// the rest by category, then by id (spec §9.3).
    #[must_use]
    pub fn plugins(&self, order: &[String]) -> Vec<InstalledPlugin> {
        let revoked: Vec<String> = self
            .registry
            .revoked()
            .iter()
            .map(ToString::to_string)
            .collect();
        let mut plugins: Vec<_> = self
            .registry
            .entries()
            .iter()
            .map(|(id, entry)| {
                let manifest = self.installed.get(id);
                let ordered = order.iter().position(|ordered| ordered == id);
                let category = manifest.map(|manifest| default_priority(manifest.category()));
                let plugin = InstalledPlugin {
                    id: id.clone(),
                    name: manifest
                        .map_or(id.as_str(), |m| {
                            m.name_in(&self.context.preferences.languages)
                        })
                        .to_owned(),
                    version: manifest
                        .map(|m| m.version().to_string())
                        .unwrap_or_default(),
                    enabled: entry.enabled,
                    requested: manifest
                        .map(|m| m.permissions().to_vec())
                        .unwrap_or_default(),
                    granted: entry.granted.clone(),
                    error: entry.crashed.clone(),
                    from: None,
                    revoked: entry
                        .developer
                        .as_ref()
                        .is_some_and(|key| revoked.contains(key)),
                    blocked: manifest.is_some_and(|m| self.is_blocked(id, m)),
                    license: self.license(id).map(|state| state.name()),
                    trial_days: self.trial_days(id),
                    token: (entry.license.clone())
                        .filter(|_| self.license(id).is_some_and(|state| state.runs())),
                    device: self.fingerprint(id),
                };
                // The entries come by id, and the sort is stable.
                ((ordered.unwrap_or(usize::MAX), Reverse(category)), plugin)
            })
            .collect();
        plugins.extend(self.guests.iter().map(|(id, guest)| {
            let manifest = &guest.manifest;
            let ordered = order.iter().position(|ordered| ordered == id);
            let category = default_priority(manifest.category());
            let plugin = InstalledPlugin {
                id: id.clone(),
                name: manifest
                    .name_in(&self.context.preferences.languages)
                    .to_owned(),
                version: manifest.version().to_string(),
                enabled: guest.enabled,
                requested: manifest.permissions().to_vec(),
                granted: guest.granted.clone(),
                error: None,
                from: Some(guest.app.clone()),
                revoked: false,
                blocked: self.is_blocked(id, manifest),
                license: self.license(id).map(|state| state.name()),
                trial_days: self.trial_days(id),
                token: guest.license.clone(),
                device: self.fingerprint(id),
            };
            (
                (ordered.unwrap_or(usize::MAX), Reverse(Some(category))),
                plugin,
            )
        }));
        plugins.sort_by_key(|(rank, _)| *rank);
        plugins.into_iter().map(|(_, plugin)| plugin).collect()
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
        let pins = self.registry.pins();
        self.installer
            .install(file, permissions, &pins, &uninstalling, now)?;
        self.arm_prompt_timer(now, timers);
        Ok(())
    }

    /// `plugin` is a standalone app's own (spec §15.8): it updates with the app, so its feed is
    /// never checked.
    pub fn updates_with_app(&mut self, plugin: &str) {
        self.with_app = Some(plugin.to_owned());
    }

    /// Fetches the update feed of every installed plugin whose manifest has one (§13.6), except
    /// those already being checked or asked about, a standalone app's own, and none while the app
    /// is a guest. When the user `asked` (Check for Plugin Updates…), a notice says once every
    /// plugin is checked that nothing was new or that one couldn't be checked; an update found
    /// says so with its prompt. Asked while nothing can be checked, a notice says why.
    pub fn check_updates(&mut self, asked: bool) -> Vec<Effect> {
        let updates = match self.updates.as_mut() {
            Some(updates) if !self.held => updates,
            _ if !asked => return Vec::new(),
            unchecked => {
                let why = match unchecked {
                    Some(_) => Message::new("updates-guest"),
                    None => Message::new("updates-off"),
                };
                return vec![Effect::Port(HostCall::Notify(HostNotice {
                    severity: Severity::Info,
                    plugin: None,
                    message: l10n::render(&why),
                }))];
            }
        };
        let mut failed = Vec::new();
        let mut checking = BTreeSet::new();
        let mut prompting = false;
        for (plugin, manifest) in &self.installed {
            let Some(feed) = manifest
                .updates()
                .filter(|_| self.with_app.as_ref() != Some(plugin))
            else {
                continue;
            };
            if updates.is_checking(plugin) {
                checking.insert(plugin.clone());
                continue;
            }
            if self.installer.is_asking(plugin) {
                // Its open prompt says what there is, so the check mustn't say nothing is new.
                prompting = true;
                continue;
            }
            let address = || UpdateError::Address {
                url: feed.to_owned(),
            };
            let fetched = Url::parse(feed)
                .map_err(|_| address())
                .and_then(|url| updates.fetch(plugin, url, None));
            match fetched {
                Ok(()) => _ = checking.insert(plugin.clone()),
                Err(e) => failed.push((plugin.clone(), e.message())),
            }
        }
        if asked {
            let round = self.round.get_or_insert_with(Round::default);
            round.waiting.extend(checking);
            round.failed |= !failed.is_empty();
            round.found |= prompting;
        }
        for (plugin, error) in failed {
            self.update_failed(&plugin, error);
        }
        self.round_over()
    }

    /// Carries on with an update check's `answer`: a feed's revocations are kept, and if it
    /// hasn't expired by `wall` its newest version is downloaded; a download that matches its
    /// feed is installed through the update prompt. A failure is logged.
    pub fn updated(
        &mut self,
        answer: Answer,
        permissions: &mut Permissions,
        now: Duration,
        wall: SystemTime,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        let answered = self.updates.as_mut().and_then(|u| u.answered(answer));
        let Some((plugin, arrived)) = answered else {
            return Vec::new();
        };
        if plugin == REVOCATIONS {
            return self.listed(arrived, permissions, timers);
        }
        if plugin == LICENSES {
            return self.refreshed(arrived, permissions, timers);
        }
        if plugin == CATALOG {
            let shelf = arrived.map_err(|e| e.message()).and_then(|arrived| {
                let (Arrived::Feed(bytes) | Arrived::Package(_, bytes)) = arrived;
                Shelf::read(&bytes, self.installer.marketplaces(), wall).map_err(|e| e.message())
            });
            self.store.arrived(shelf);
            return Vec::new();
        }
        if let Some(release) = self.store.downloaded(&plugin) {
            return self.store_downloaded(&plugin, &release, arrived, permissions, now, timers);
        }
        let mut effects = Vec::new();
        let arrived = arrived.and_then(|arrived| {
            self.arrived(&plugin, arrived, wall, permissions, timers, &mut effects)
        });
        let (failed, found) = match arrived {
            Ok(Some((version, package))) => {
                match self.install(&mut &*package, permissions, now, timers) {
                    Ok(()) => {
                        self.offered.insert(plugin.clone(), version);
                        (None, true)
                    }
                    Err(e) => (Some(e.message()), false),
                }
            }
            Ok(None) => (None, false),
            Err(e) => (Some(e.message()), false),
        };
        let done = !self
            .updates
            .as_ref()
            .is_some_and(|u| u.is_checking(&plugin));
        if let Some(round) = self.round.as_mut().filter(|_| done)
            && round.waiting.remove(&plugin)
        {
            round.failed |= failed.is_some();
            round.found |= found;
        }
        if let Some(error) = failed {
            self.update_failed(&plugin, error);
        }
        effects.extend(self.round_over());
        effects
    }

    /// Opens the in-app store at `wall` (ADR 0032 §8): the marketplace's catalog is fetched
    /// unless one still fresh is shown or one is on its way. Without a marketplace key or the
    /// network, or while the app is a guest, the store is unavailable.
    pub fn open_store(&mut self, wall: SystemTime) {
        if !self.store.wants_catalog(wall) {
            return;
        }
        let updates = self
            .updates
            .as_mut()
            .filter(|u| u.has_market() && !self.held);
        match updates {
            Some(updates) if !self.installer.marketplaces().is_empty() => {
                match updates.fetch_catalog() {
                    Ok(()) => self.store.loading(),
                    Err(e) => self.store.failed(e.message()),
                }
            }
            _ => self.store.unavailable(),
        }
    }

    /// Shows the store's listings with `text`, in `category` when given.
    pub fn search_store(&mut self, text: String, category: Option<String>) {
        self.store.search(text, category);
    }

    /// Downloads the package of `plugin`'s listing in the store, to install it through the
    /// permission prompt once it arrives and matches the listing. A download or prompt of it
    /// already under way is left to finish.
    pub fn install_from_store(&mut self, plugin: &str) -> Result<(), StoreError> {
        let release = self
            .store
            .listing(plugin)
            .ok_or_else(|| StoreError::NotListed(plugin.to_owned()))?
            .listing
            .release
            .clone();
        let updates = self
            .updates
            .as_mut()
            .expect("a catalog came through updates");
        if updates.is_checking(plugin) || self.installer.is_asking(plugin) {
            return Ok(());
        }
        let url = Url::parse(&release.url).expect("a verified catalog's URLs parse");
        updates
            .fetch(plugin, url, Some(release.clone()))
            .expect("a verified catalog's URLs are reachable");
        self.store.downloading(plugin, release);
        Ok(())
    }

    /// The store as the hosts show it.
    pub fn store_view(&self) -> StoreView {
        let installed = |plugin: &str| self.installed_version(plugin).cloned();
        self.store.view(self.installer.host_version(), &installed)
    }

    /// Moves whenever the store changes; the installed versions it shows move the registry's.
    pub fn store_revision(&self) -> u64 {
        self.store.revision()
    }

    /// Installs the package of `plugin` the store downloaded, once it is `release`'s, through the
    /// permission prompt; one that didn't arrive or isn't is a notice.
    fn store_downloaded(
        &mut self,
        plugin: &str,
        release: &Release,
        arrived: Result<Arrived, UpdateError>,
        permissions: &Permissions,
        now: Duration,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        let installed = arrived
            .and_then(|arrived| {
                let (Arrived::Feed(bytes) | Arrived::Package(_, bytes)) = arrived;
                check_download(release, plugin, &bytes, Source::Store)?;
                Ok(bytes)
            })
            .map_err(|e| e.message())
            .and_then(|bytes| {
                self.install(&mut &*bytes, permissions, now, timers)
                    .map_err(|e| e.message())
            });
        let Err(error) = installed else {
            return Vec::new();
        };
        let message = Message::new("store-not-installed").arg("error", error);
        vec![Effect::Port(HostCall::Notify(HostNotice {
            severity: Severity::Error,
            plugin: Some(plugin.to_owned()),
            message: l10n::render(&message),
        }))]
    }

    /// Applies the marketplace's revocation list that `arrived` (ADR 0032 §5): its key revocations,
    /// the lifts of blocks, version blocks and license revocations, each kept only when a key it
    /// may come from signed it. Kept entries are dropped only by an unblock, which is kept itself,
    /// so an older list changes nothing. A list that didn't
    /// arrive or doesn't read is logged, and the next day's check tries again.
    fn listed(
        &mut self,
        arrived: Result<Arrived, UpdateError>,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        let list = arrived.map_err(|e| e.message()).and_then(|arrived| {
            let (Arrived::Feed(bytes) | Arrived::Package(_, bytes)) = arrived;
            RevocationList::parse(&bytes).map_err(|e| e.message())
        });
        let list = match list {
            Ok(list) => list,
            Err(error) => {
                self.revocations_failed(error);
                return Vec::new();
            }
        };
        // An entry no key it may come from signed is dropped; one whose store fails is kept by
        // the next day's list.
        let mut effects = Vec::new();
        for revocation in list.revocations {
            effects.extend(
                self.revoke(revocation, permissions, timers)
                    .unwrap_or_default(),
            );
        }
        // Unblocks first, so a block lifted in the same list disables nothing.
        for unblock in list.unblocks {
            _ = self.unblock(unblock);
        }
        for block in list.blocks {
            effects.extend(self.block(block, permissions, timers).unwrap_or_default());
        }
        // Applied in memory and saved once: a list may carry many.
        if let Ok(true) = self
            .registry
            .revoke_licenses(list.licenses, &self.license_keys())
        {
            let stopped = self.relicense_running(timers);
            effects.extend(self.settle(stopped, permissions, timers));
        }
        effects
    }

    fn revocations_failed(&self, error: Message) {
        let message = Message::new("revocations-failed").arg("error", error);
        self.logger.log(&Record {
            level: Level::Warn,
            plugin: None,
            message: &l10n::english(&message),
            fields: &[],
        });
    }

    /// The notice that ends an on-demand check once nothing it waits for is left.
    fn round_over(&mut self) -> Vec<Effect> {
        let Some(round) = self.round.take_if(|round| round.waiting.is_empty()) else {
            return Vec::new();
        };
        let (severity, message) = match round {
            Round { failed: true, .. } => (Severity::Warning, Message::new("updates-failed")),
            Round { found: true, .. } => return Vec::new(),
            Round { .. } => (Severity::Info, Message::new("updates-none")),
        };
        vec![Effect::Port(HostCall::Notify(HostNotice {
            severity,
            plugin: None,
            message: l10n::render(&message),
        }))]
    }

    fn update_failed(&self, plugin: &str, error: Message) {
        let message = Message::new("update-failed").arg("error", error);
        self.log(Level::Warn, plugin, &l10n::english(&message));
    }

    /// What arrived for `plugin`, checked: a feed's revocations are kept and its newest version
    /// fetched, unless the user declined it or a newer one; a package that matches its feed is
    /// returned to install, with its version. Nothing is done for a plugin uninstalled meanwhile.
    fn arrived(
        &mut self,
        plugin: &str,
        arrived: Arrived,
        wall: SystemTime,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
        effects: &mut Vec<Effect>,
    ) -> Result<Option<(Version, Vec<u8>)>, UpdateError> {
        let Some(installed) = self.installed_version(plugin).cloned() else {
            return Ok(None);
        };
        match arrived {
            Arrived::Feed(bytes) => {
                let file = FeedFile::parse(&bytes)?;
                for revocation in file.revocations.clone() {
                    // One no key it may come from signed is dropped; a store that fails is
                    // tried again by the next check, which delivers it again.
                    effects.extend(
                        self.revoke(revocation, permissions, timers)
                            .unwrap_or_default(),
                    );
                }
                let pins = self.registry.pins();
                let mut releases = file.verify(plugin, &pins.pin(plugin), &pins.revoked, wall)?;
                // A blocked version isn't downloaded only for the installer to refuse it.
                releases.retain(|release| pins.blocked(plugin, &release.version).is_none());
                let host = self.installer.host_version();
                let declined = self
                    .registry
                    .get(plugin)
                    .and_then(|e| e.declined.as_deref());
                let declined = declined.and_then(|text| Version::parse(text).ok());
                let offer = newest(&releases, &installed, host).filter(|release| {
                    declined.as_ref().is_none_or(|declined| {
                        Version::parse(&release.version).is_ok_and(|v| v > *declined)
                    })
                });
                if let Some(release) = offer {
                    let url = Url::parse(&release.url).expect("a verified feed's URLs parse");
                    let updates = self.updates.as_mut().expect("only updates answer");
                    updates.fetch(plugin, url, Some(release.clone()))?;
                }
                Ok(None)
            }
            Arrived::Package(release, bytes) => {
                check_download(&release, plugin, &bytes, Source::Feed)?;
                let version =
                    Version::parse(&release.version).expect("a verified feed's versions parse");
                Ok(Some((version, bytes)))
            }
        }
    }

    /// Whether the user is being asked to install `plugin`.
    pub fn is_asking(&self, plugin: &str) -> bool {
        self.installer.is_asking(plugin)
    }

    /// The version of `plugin`'s installed code, if it is installed and can be read.
    pub fn installed_version(&self, plugin: &str) -> Option<&Version> {
        self.installed.get(plugin).map(Manifest::version)
    }

    /// Whether an update of installed `plugin` keeps the notch open on its page: its new
    /// manifest's `keepPageOnUpdate`. A copy side-loaded over it runs, so it does (§9.5).
    pub fn keeps_page_on_update(&self, plugin: &str) -> bool {
        self.side_loaded.contains_key(plugin)
            || self
                .installed
                .get(plugin)
                .is_none_or(Manifest::keeps_page_on_update)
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

    /// The user's preferences changed (§11.2): later launches, crash restarts included, read them.
    pub fn set_preferences(&mut self, preferences: Preferences) {
        self.installer.set_languages(preferences.languages.clone());
        self.lifecycle.set_preferences(&preferences);
        self.context.preferences = preferences;
    }

    /// The preferences plugins were last told.
    #[must_use]
    pub fn preferences(&self) -> &Preferences {
        &self.context.preferences
    }

    /// The OS plugins run as changed (the simulator's choice, §16): later launches run as it.
    pub fn set_platform(&mut self, platform: Platform) {
        self.context.platform = platform;
    }

    /// Enables `plugin`, or re-enables it after crashes, and starts it with fresh crash and strike
    /// counts. One still stopping starts once it has stopped.
    pub fn enable(
        &mut self,
        plugin: &str,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, ManagerError> {
        if let Some(guest) = self.guests.get_mut(plugin) {
            guest.enabled = true;
            let effects = self.restart(plugin, timers);
            return Ok(self.settle(effects, permissions, timers));
        }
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
        match self.guests.get_mut(plugin) {
            Some(guest) => guest.enabled = false,
            None => self.registry.disable(plugin)?,
        }
        self.restarting.remove(plugin);
        let effects = self.lifecycle.stop(plugin, timers);
        Ok(self.settle(effects, permissions, timers))
    }

    /// Completes the install `decision` answers and records it. A new plugin starts if it was
    /// enabled (there was room); an update of an enabled one stops it and starts the new code. A
    /// standalone app's own plugin, disabled at a blocked version, is enabled by the update that
    /// fixes it: the app's menu lists it only while disabled (spec §15.8).
    pub fn decide(
        &mut self,
        decision: PermissionDecision,
        permissions: &mut Permissions,
        now: Duration,
        timers: &dyn Scheduler,
    ) -> Result<(Installed, Vec<Effect>), ManagerError> {
        let asked = self.installer.asking(decision.request_id);
        let version = asked.map(|m| m.version().clone());
        let unblocks = (asked.map(|m| m.id().to_owned())).filter(|id| {
            self.with_app.as_ref() == Some(id)
                && self.registry.get(id).is_some_and(|entry| !entry.enabled)
                && (self.installed.get(id)).is_some_and(|m| self.is_blocked(id, m))
        });
        // The grants are stored before the code is committed, and put back if the copy fails, so
        // code and grants change together (§12.3).
        let pins = self.registry.pins();
        let registry = &mut self.registry;
        let mut recorded = None;
        let installed = self.installer.decide(
            decision,
            permissions,
            &pins,
            now,
            |id, granted, developer| {
                let before = registry
                    .get(id)
                    .map(|entry| (entry.granted.clone(), entry.developer.clone()));
                registry.add(id, granted.to_vec(), developer)?;
                recorded = Some((id.to_owned(), before));
                Ok::<_, ManagerError>(())
            },
        );
        // Deciding asks the next install of the same plugin that waited, if any.
        self.arm_prompt_timer(now, timers);
        let installed = match installed {
            Ok(installed) => installed,
            Err(e) => {
                if let Some((id, before)) = recorded {
                    self.put_back(&id, before);
                }
                return Err(e);
            }
        };
        let id = installed.plugin.as_str();
        // The feed's offer is answered: a later install of that version is the user's own.
        if version.is_some_and(|v| self.offered.get(id) == Some(&v)) {
            self.offered.remove(id);
        }
        // The code was just written and checked, so only a failing disk leaves the old manifest.
        let manifest = installed_manifest(&*self.files, id).map(|m| (id.to_owned(), m));
        self.installed.extend(manifest);
        // The installer refuses a blocked version, so this one is fixed.
        if unblocks.as_deref() == Some(id)
            && let Err(e) = self.registry.enable(id)
        {
            let message = format!("not enabled after its fixed update: {e}");
            self.log(Level::Error, id, &message);
        }
        let enabled = self.registry.get(id).is_some_and(|entry| entry.enabled);
        let effects = if enabled {
            self.restart(id, timers)
        } else {
            Vec::new()
        };
        let effects = self.settle(effects, permissions, timers);
        Ok((installed, effects))
    }

    /// Cancels the install whose prompt the user declined, and returns its plugin id (see
    /// [`Installer::decline`]).
    pub fn decline(
        &mut self,
        request_id: RequestId,
        now: Duration,
        timers: &dyn Scheduler,
    ) -> Result<String, InstallError> {
        let version = self
            .installer
            .asking(request_id)
            .map(|m| m.version().clone());
        let plugin = self.installer.decline(request_id, now)?;
        // Declining asks the next install of the same plugin that waited, if any.
        self.arm_prompt_timer(now, timers);
        // The request was asked, so it had a version: only the feed's own offer is remembered.
        if let Some(version) = version.filter(|v| self.offered.get(&plugin) == Some(v)) {
            self.offered.remove(&plugin);
            if let Err(e) = self.registry.decline(&plugin, version.to_string()) {
                let message = format!("declined update not remembered: {e}");
                self.log(Level::Warn, &plugin, &message);
            }
        }
        Ok(plugin)
    }

    /// Replaces what the user granted `plugin`: stored for an installed one, kept in memory for
    /// any other, such as one side-loaded or about to be. A running one hears of the change.
    pub fn grant(
        &mut self,
        plugin: &str,
        granted: Vec<Permission>,
        permissions: &mut Permissions,
    ) -> Result<(), RegistryError> {
        if self.registry.get(plugin).is_some() {
            self.registry.set_grants(plugin, granted, permissions)?;
        } else {
            if let Some(guest) = self.guests.get_mut(plugin) {
                guest.granted.clone_from(&granted);
            }
            permissions.set_grants(plugin, granted);
        }
        self.lifecycle.tell_grants(plugin, permissions);
        Ok(())
    }

    /// Runs `code` in developer mode without installing it, in place of any installed plugin of
    /// its id until [`Self::unload`], with its package images, `assets` by their paths in the
    /// package. Its manifest and images are checked as an install checks them.
    pub fn side_load(
        &mut self,
        code: Code,
        assets: BTreeMap<String, Vec<u8>>,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, SideLoadError> {
        self.put_side_loaded(code, assets, Some(false), permissions, timers)
    }

    /// Replaces a side-loaded plugin's code, for hot reload: the running build unloads, then the
    /// new one starts with the next generation.
    pub fn reload(
        &mut self,
        code: Code,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, SideLoadError> {
        self.put_side_loaded(code, BTreeMap::new(), Some(true), permissions, timers)
    }

    /// Side-loads `code` with its package images, `assets` by their paths in the package, or
    /// reloads it if its id is side-loaded already (spec §13.4, §16). The images are checked with
    /// the code as a package's files are (§12.1), and its `Image`s read them, never an installed
    /// copy's.
    pub fn load_dev(
        &mut self,
        code: Code,
        assets: BTreeMap<String, Vec<u8>>,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, SideLoadError> {
        self.put_side_loaded(code, assets, None, permissions, timers)
    }

    /// Stops a side-loaded plugin. An enabled install of its id starts again once it has stopped.
    pub fn unload(
        &mut self,
        plugin: &str,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, SideLoadError> {
        if self.side_loaded.remove(plugin).is_none() {
            return Err(SideLoadError::NotLoaded(plugin.to_owned()));
        }
        self.manifests.remove(plugin);
        let effects = if self.registry.get(plugin).is_some_and(|entry| entry.enabled) {
            self.restart(plugin, timers)
        } else {
            self.restarting.remove(plugin);
            self.lifecycle.stop(plugin, timers)
        };
        Ok(self.settle(effects, permissions, timers))
    }

    /// Runs a guest app's plugin from the package it sent (spec §15.8), with its store and the grants
    /// it sent of what its manifest declares; never installed. A plugin installed or side-loaded
    /// here isn't replaced. Registered again, it is an update: the running copy stops and the new
    /// one starts, unless the user turned it off here.
    pub fn host_guest(
        &mut self,
        guest: Guest,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, SideLoadError> {
        let invalid = SideLoadError::Invalid;
        let package = read_package_file(&mut guest.package.as_slice())
            .map_err(|e| invalid(InstallError::Package(e)))?;
        let (manifest, _) =
            parse_for_host(&package.manifest, self.installer.host_version()).map_err(invalid)?;
        check_abi(&manifest).map_err(invalid)?;
        let id = manifest.id().to_owned();
        let version = manifest.version().to_string();
        if let Some(block) = (self.registry.blocks().iter()).find(|b| b.covers(&id, &version)) {
            let reason = block.reason.clone();
            return Err(invalid(InstallError::Blocked {
                plugin: id,
                version,
                reason,
            }));
        }
        if self.registry.get(&id).is_some() || self.side_loaded.contains_key(&id) {
            return Err(SideLoadError::AlreadyLoaded(id));
        }
        let files = MemoryPluginFiles::default();
        files
            .replace(&id, &package)
            .expect("a new in-memory store has room");
        let code = Code {
            manifest: package.manifest,
            bundle: package.code,
            source_map: package.source_map,
        };
        let mut start = self.start_from(&id, &manifest, code, false);
        start.info.locales = catalogs(&files, &id);
        start.assets = Some(Arc::new(files));
        start.store = start.store.is_some().then_some(guest.store);
        let granted = crate::handoff::granted(&manifest, &guest.granted);
        permissions.set_grants(&id, granted.clone());
        let enabled = self.guests.get(&id).is_none_or(|hosted| hosted.enabled);
        let hosted = Hosted {
            start,
            manifest,
            app: guest.app,
            granted,
            enabled,
            license: guest.license,
            device: guest.device,
            open_license: guest.open_license,
        };
        self.guests.insert(id.clone(), hosted);
        let effects = self.restart(&id, timers);
        Ok(self.settle(effects, permissions, timers))
    }

    /// Stops a guest app's plugin and forgets it: its app took it back, or closed.
    pub fn drop_guest(
        &mut self,
        plugin: &str,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, SideLoadError> {
        if self.guests.remove(plugin).is_none() {
            return Err(SideLoadError::NotLoaded(plugin.to_owned()));
        }
        self.manifests.remove(plugin);
        permissions.forget(plugin);
        self.restarting.remove(plugin);
        let effects = self.lifecycle.stop(plugin, timers);
        Ok(self.settle(effects, permissions, timers))
    }

    /// Side-loads `code`; `reload` says whether its id must be side-loaded already, `None` either.
    fn put_side_loaded(
        &mut self,
        code: Code,
        assets: BTreeMap<String, Vec<u8>>,
        reload: Option<bool>,
        permissions: &mut Permissions,
        timers: &dyn Scheduler,
    ) -> Result<Vec<Effect>, SideLoadError> {
        // A side-load isn't a package, so its `build.abi` isn't checked (§13.4).
        let (manifest, warnings) = parse_for_host(&code.manifest, self.installer.host_version())
            .map_err(SideLoadError::Invalid)?;
        let id = manifest.id().to_owned();
        // The uninstall's removal, not a restart, follows its stop.
        if self.uninstaller.is_uninstalling(&id) {
            return Err(SideLoadError::Invalid(InstallError::Uninstalling(id)));
        }
        match (self.side_loaded.contains_key(&id), reload) {
            (true, Some(false)) => return Err(SideLoadError::AlreadyLoaded(id)),
            (false, Some(true)) => return Err(SideLoadError::NotLoaded(id)),
            _ => {}
        }
        let files = dev_files(&id, &code, &assets)
            .map_err(|e| SideLoadError::Invalid(InstallError::Package(e)))?;
        for warning in warnings {
            self.log(Level::Warn, &id, &warning);
        }
        let mut start = self.start_from(&id, &manifest, code, true);
        start.info.locales = catalogs(&*files, &id);
        start.assets = Some(files);
        self.side_loaded.insert(id.clone(), (start, manifest));
        let effects = self.restart(&id, timers);
        Ok(self.settle(effects, permissions, timers))
    }

    /// Stops `plugin` and starts it again from its code once it has stopped, or at once if it
    /// wasn't running.
    fn restart(&mut self, plugin: &str, timers: &dyn Scheduler) -> Vec<Effect> {
        let mut effects = self.lifecycle.stop(plugin, timers);
        if self.lifecycle.is_running(plugin) {
            self.restarting.insert(plugin.to_owned());
        } else {
            effects.extend(self.start(plugin, timers));
        }
        effects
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
        self.offered.remove(plugin);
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
        if let Some((at, left)) = self.claim
            && at == timer
        {
            self.claim = None;
            self.refresh_licenses();
            if left > 1 && !self.unclaimed().is_empty() {
                self.claim = Some((timers.set_timeout(CLAIM_EVERY), left - 1));
            }
            return Some(Vec::new());
        }
        if self.prompt_timer == Some(timer) {
            self.prompt_timer = None;
            self.installer.expire(now);
            self.arm_prompt_timer(now, timers);
            return Some(Vec::new());
        }
        if let Some(updates) = self.updates.as_mut().filter(|u| u.owns(timer)) {
            updates.arm(CHECK_EVERY, timers);
            // A guest app's core leaves the list to the app that hosts, but refreshes its own
            // tokens: they are bound to its device key.
            if !self.held
                && let Err(e) = updates.fetch_revocations()
            {
                self.revocations_failed(e.message());
            }
            self.refresh_licenses();
            // A trial or a subscription that expired while running stops within a day.
            let effects = self.relicense_running(timers);
            let mut effects = self.settle(effects, permissions, timers);
            effects.extend(self.check_updates(false));
            return Some(effects);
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
                        let message = format!("the crash couldn't be recorded: {e}");
                        self.log(Level::Error, plugin, &message);
                    }
                }
                Effect::Stopped(plugin) if self.uninstaller.is_uninstalling(plugin) => {
                    match self.uninstaller.unloaded(plugin, permissions) {
                        Ok(()) => self.forget(plugin),
                        Err(e) => settled.push(notice(plugin, &e.message())),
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

    /// Puts back the grants and pin stored for `plugin` before an install whose copy failed, or drops
    /// the entry of a new one. If that can't be saved, the stored grants are the user's latest
    /// answer, still checked against the old code's declared permissions (ADR 0009).
    fn put_back(&mut self, plugin: &str, before: Option<(Vec<Permission>, Option<String>)>) {
        let restored = match before {
            Some((granted, developer)) => self.registry.add(plugin, granted, developer).map(|_| ()),
            None => self.registry.remove(plugin),
        };
        if let Err(e) = restored {
            let message = format!("the failed install couldn't be undone in the registry: {e}");
            self.log(Level::Error, plugin, &message);
        }
    }

    /// Drops an uninstalled plugin's registry entry. If that can't be saved, the next load drops
    /// it, as its code is gone.
    fn forget(&mut self, plugin: &str) {
        self.manifests.remove(plugin);
        self.installed.remove(plugin);
        if let Err(e) = self.registry.remove(plugin) {
            self.log(
                Level::Error,
                plugin,
                &format!("the uninstall couldn't be recorded: {e}"),
            );
        }
    }

    /// Starts `plugin` from its side-loaded or else its installed code. Installed code that can't
    /// be read, or that this host no longer runs, disables it like crashes do, so Settings shows
    /// why beside "Re-enable".
    fn start(&mut self, plugin: &str, timers: &dyn Scheduler) -> Vec<Effect> {
        if self.held {
            return Vec::new();
        }
        let code = match (self.side_loaded.get(plugin), self.guests.get(plugin)) {
            (Some(side_loaded), _) => Ok(side_loaded.clone()),
            (None, Some(guest)) if !guest.enabled => return Vec::new(),
            (None, Some(guest)) => Ok((guest.start.clone(), guest.manifest.clone())),
            (None, None) => self.read(plugin),
        };
        match code {
            Ok((start, manifest)) => {
                // Developer Mode runs a side-loaded paid plugin without a license (§13.4).
                if !self.side_loaded.contains_key(plugin)
                    && let Some(why) = self.unlicensed(plugin, &manifest)
                {
                    return vec![notice_as(Severity::Warning, plugin, &why)];
                }
                self.manifests.insert(plugin.to_owned(), manifest);
                self.lifecycle.start(start, timers)
            }
            Err(error) => {
                let message = Message::new("plugin-not-started")
                    .arg("plugin", plugin)
                    .arg("error", error.as_str());
                vec![
                    notice(plugin, &message),
                    Effect::Crashed {
                        plugin: plugin.to_owned(),
                        error,
                        disabled: true,
                    },
                ]
            }
        }
    }

    /// `plugin`'s installed code, checked as an install checks it on every load: the host may
    /// have been downgraded since (§11.7).
    fn read(&self, plugin: &str) -> Result<(Start, Manifest), String> {
        // Settings shows it beside "Re-enable" as the user's notice said it.
        let unreadable = |reason: Arg| {
            l10n::render(&Message::new("plugin-code-unreadable").arg("error", reason))
        };
        let code = self
            .files
            .code(plugin)
            .map_err(|e| unreadable(e.to_string().into()))?
            .ok_or_else(|| unreadable(Message::new("plugin-code-missing").into()))?;
        let (manifest, _) =
            parse_for_host(&code.manifest, self.installer.host_version()).map_err(|e| match e {
                InstallError::Manifest(e) => unreadable(e.to_string().into()),
                engines => l10n::render(&engines.message()),
            })?;
        check_abi(&manifest).map_err(|e| l10n::render(&e.message()))?;
        let mut start = self.start_from(plugin, &manifest, code, false);
        start.info.locales = catalogs(&*self.files, plugin);
        Ok((start, manifest))
    }

    /// How `plugin` starts from `code`, whose manifest is `manifest`. A `developer` one is checked
    /// strictly, may reach this machine, and keeps its source map for its stacks.
    fn start_from(&self, plugin: &str, manifest: &Manifest, code: Code, developer: bool) -> Start {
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
            host_version: self.installer.host_version().to_owned(),
            platform: context.platform,
            environment: context.environment,
            preferences: context.preferences.clone(),
            locales: BTreeMap::new(),
            default_locale: manifest.default_locale().map(str::to_owned),
            features: context.features.clone(),
            generation: 0,
            storage: None,
            granted: Vec::new(),
            state: context.state,
            display: context.display.clone(),
            stores: None,
        };
        let load = Load {
            plugin: plugin.to_owned(),
            bundle: code.bundle,
            declared,
            source_map: code.source_map,
        };
        let network = Scope {
            hosts: manifest.network_hosts().to_vec(),
            developer,
        };
        Start {
            load,
            store,
            assets: (!developer).then(|| Arc::clone(&self.files)),
            info,
            mode: if developer {
                Mode::Dev
            } else {
                Mode::Production
            },
            network,
        }
    }

    fn log(&self, level: Level, plugin: &str, message: &str) {
        self.logger.log(&Record {
            level,
            plugin: Some(plugin),
            message,
            fields: &[],
        });
    }
}

fn notice(plugin: &str, message: &Message) -> Effect {
    notice_as(Severity::Error, plugin, message)
}

fn notice_as(severity: Severity, plugin: &str, message: &Message) -> Effect {
    Effect::Port(HostCall::Notify(HostNotice {
        severity,
        plugin: Some(plugin.to_owned()),
        message: l10n::render(message),
    }))
}

/// `plugin`'s message catalogs in `files`, parsed. They were checked as the package was read, so
/// one that can't be read now reads as empty, and its ids show as themselves.
fn catalogs(files: &dyn PluginFiles, plugin: &str) -> BTreeMap<String, Map<String, Json>> {
    let read = files.locales(plugin).unwrap_or_default();
    (read.into_iter())
        .map(|(language, bytes)| (language, serde_json::from_slice(&bytes).unwrap_or_default()))
        .collect()
}

/// Plugin `id`'s side-loaded `code` and `assets` checked as a package's files are (spec §12.1),
/// kept in memory for its `Image`s to read.
fn dev_files(
    id: &str,
    code: &Code,
    assets: &BTreeMap<String, Vec<u8>>,
) -> Result<Arc<dyn PluginFiles>, PackageError> {
    if let Some(path) = (assets.keys()).find(|path| !is_asset(path) && locale_of(path).is_none()) {
        return Err(PackageError::UnexpectedFile(path.clone()));
    }
    let mut files = vec![
        ("notcho.json", code.manifest.as_bytes()),
        ("index.js", code.bundle.as_bytes()),
    ];
    if let Some(map) = &code.source_map {
        files.push(("index.js.map", map.as_bytes()));
    }
    files.extend(
        assets
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.as_slice())),
    );
    let mut archive = MemoryArchive::new(files);
    // Nothing is compressed on the way, so only the 50 MB unpacked limit applies.
    archive.size = 0;
    let package = read_package(&mut archive)?;
    let memory = MemoryPluginFiles::default();
    memory
        .replace(id, &package)
        .expect("a new in-memory store has room");
    Ok(Arc::new(memory))
}
