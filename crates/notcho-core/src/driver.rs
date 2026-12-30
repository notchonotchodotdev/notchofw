//! The driver (spec §5.1, §8, §9): the core's [`Logic`]. Each input steps the notches' state
//! machines, the [`Stage`] and the plugin [`Manager`] together. What plugins send reaches the
//! stage; what the stage asks reaches the machines; after the input's other events the stage
//! weighs its alerts (§9.4 rule 5). Then plugins hear what became visible (§9.5) and the public
//! state, hosts get a state frame for every notch that changed, and the stage learns what the
//! notch shows.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::sync::Arc;

use notcho_protocol::bridge::{Platform, Preferences};
use notcho_protocol::event::{HostEvent, Key, SystemEvent};
use notcho_protocol::frame::{Animation, RenderFrame, StateFrame, VisiblePlugins};
use notcho_protocol::geometry::{DisplayId, DisplayInfo};
use notcho_protocol::manifest::{Manifest, Version};
use notcho_protocol::permission::Permission;
use notcho_protocol::state::{NotchState, PublicState};
use notcho_protocol::wire::Arbitration;
use serde_json::{Value as Json, json};

use crate::actor::{Input, Logic};
use crate::bundled;
use crate::clock::Clock;
use crate::host::HostCall;
use crate::installer::{Code, InstallError};
use crate::kv::KvStore;
use crate::lifecycle::Effect;
use crate::log::{Level, Logger, Record};
use crate::manager::{Guest, InstalledPlugin, Manager, ManagerError, SideLoadError};
use crate::package::read_package_file;
use crate::permissions::Permissions;
use crate::presentation::{self, Lifecycle as Call, Sequence, Stage, Staged, Visible};
use crate::registry::RegistryError;
use crate::scheduler::{Scheduler, TimerId};
use crate::services::settings::{Setting, SettingsService, UserSettings};
use crate::services::storage::Storage;
use crate::state::{Context, Event, Notch, Notches, notch_displays};
use crate::store::StoreError;
use crate::updates::Answer;

pub struct Driver {
    manager: Manager,
    permissions: Permissions,
    settings: SettingsService,
    clock: Arc<dyn Clock>,
    logger: Arc<dyn Logger>,
    notches: Notches,
    displays: Vec<DisplayInfo>,
    stage: Stage,
    /// The page the panel shows, while it shows one.
    page: Option<String>,
    /// The compact owner and the page plugins were last told are visible.
    visible: (Option<String>, Option<String>),
    /// The state frame each display last got.
    drawn: HashMap<DisplayId, StateFrame>,
    /// The public state and display plugins were last told about.
    told: (PublicState, Option<DisplayInfo>),
    /// The host's Reduce Motion setting: cross-fades instead of springs.
    reduce_motion: bool,
    /// Plugins being uninstalled that haven't stopped yet: the stage forgets them once gone.
    uninstalling: HashSet<String>,
    /// Plugins updating whose manifest turns `keepPageOnUpdate` off: their next stop takes them
    /// off the stage, until their new copy loads.
    updating_afresh: HashSet<String>,
    /// What the current input asks of hosts so far.
    calls: Vec<HostCall>,
    /// The animations the machines presented during the current input, by display.
    presented: Vec<(DisplayId, Animation)>,
    /// Bundled plugins asking for their permissions: the version offered and where to remember it.
    offering: HashMap<String, (Version, Arc<dyn KvStore>)>,
    /// The arbitration hosts were last sent, once [`Self::arbitrate`] asked for it.
    arbitrated: Option<Option<Arbitration>>,
}

impl Driver {
    /// Enables the plugins an earlier build stored in settings, then starts every enabled plugin.
    /// Their load info carries the manager's display until the host's first displays arrive.
    /// `timers` must be the actor's scheduler, which fires the deadlines the launch arms. Frames are
    /// numbered on `frames`, which outlives a core crash.
    pub fn new(
        mut manager: Manager,
        mut permissions: Permissions,
        mut settings: SettingsService,
        clock: Arc<dyn Clock>,
        logger: Arc<dyn Logger>,
        timers: &dyn Scheduler,
        frames: Sequence,
    ) -> Self {
        let mut effects = Vec::new();
        for plugin in settings.take_legacy_enabled() {
            match manager.enable(&plugin, &mut permissions, timers) {
                Ok(enabled) => effects.extend(enabled),
                Err(e) => log(
                    &*logger,
                    Some(&plugin),
                    &format!("not enabled from settings: {e}"),
                ),
            }
        }
        effects.extend(manager.launch(&mut permissions, timers));
        let mut stage = Stage::new(frames);
        stage.set_user_order(settings.current().priority_order.clone());
        let mut driver = Self {
            manager,
            permissions,
            settings,
            clock,
            logger,
            notches: Notches::default(),
            displays: Vec::new(),
            stage,
            page: None,
            visible: (None, None),
            drawn: HashMap::new(),
            told: (PublicState::Compact, None),
            reduce_motion: false,
            uninstalling: HashSet::new(),
            updating_afresh: HashSet::new(),
            calls: Vec::new(),
            presented: Vec::new(),
            offering: HashMap::new(),
            arbitrated: None,
        };
        // No notch until the host lists its displays: alerts wait for one.
        driver.show();
        driver.apply(effects, timers);
        driver
    }

    #[must_use]
    pub fn manager(&self) -> &Manager {
        &self.manager
    }

    /// From the next input on, sends hosts the stage's arbitration whenever it changes
    /// (`Presenter::arbitration`), for the simulator's panel (§16).
    pub fn arbitrate(&mut self) {
        self.arbitrated = Some(None);
    }

    /// The OS plugins run as from their next load on (the simulator's choice, §16).
    pub fn set_platform(&mut self, platform: Platform) {
        self.manager.set_platform(platform);
    }

    /// What `plugin` is granted, installed or not.
    #[must_use]
    pub fn granted(&self, plugin: &str) -> &[Permission] {
        self.permissions.granted(plugin)
    }

    /// A running plugin's store, for the simulator's storage editor (§16); `None` when it isn't
    /// running or doesn't declare `storage`.
    pub fn storage(&mut self, plugin: &str) -> Option<&mut Storage> {
        self.manager.lifecycle().storage(plugin)
    }

    #[must_use]
    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// Every installed plugin, in the user's priority order (spec §15.6).
    #[must_use]
    pub fn plugins(&self) -> Vec<InstalledPlugin> {
        self.manager.plugins(&self.settings().priority_order)
    }

    /// The user's settings as they apply now.
    #[must_use]
    pub fn settings(&self) -> &UserSettings {
        self.settings.current()
    }

    fn host_event(&mut self, event: HostEvent, timers: &dyn Scheduler) -> Vec<Effect> {
        match event {
            HostEvent::DisplaysChanged(displays) => {
                let shown = notch_displays(&displays, &self.settings.current().display);
                self.manager.lifecycle().displays_changed(&displays);
                self.displays = displays;
                let presented = self.notches.layout(shown, timers);
                self.presented.extend(presented);
                self.show();
            }
            HostEvent::Pointer(pointer) => self.step(|notches, context| {
                notches.pointer(&pointer.display, pointer.kind, context, timers)
            }),
            HostEvent::SelectPage { plugin } => self.select_page(&plugin),
            HostEvent::Key(key) => {
                self.turn_page(key.key);
                self.machine(&Event::Key(key.key), timers);
            }
            HostEvent::Hotkey { display } => {
                self.step(|notches, context| notches.hotkey(&display, context, timers));
            }
            HostEvent::Focus(focused) => self.machine(&Event::Focus(focused), timers),
            HostEvent::System(event) => {
                if event == SystemEvent::DidWake {
                    self.manager.lifecycle().wake();
                }
                self.machine(&Event::System(event), timers);
            }
            HostEvent::UiEvent(event) => {
                let lifecycle = self.manager.lifecycle();
                lifecycle.on_ui_event(&event, &mut self.permissions);
            }
            HostEvent::ClipboardText { request_id, text } => {
                let lifecycle = self.manager.lifecycle();
                lifecycle.on_clipboard_text(request_id, text, timers);
            }
            HostEvent::PermissionDecision(decision) => {
                let now = self.clock.monotonic();
                let permissions = &mut self.permissions;
                match self.manager.decide(decision, permissions, now, timers) {
                    Ok((installed, effects)) => {
                        self.answered(&installed.plugin);
                        if !self.manager.keeps_page_on_update(&installed.plugin) {
                            self.updating_afresh.insert(installed.plugin);
                        }
                        return effects;
                    }
                    Err(e) => log(&*self.logger, None, &format!("install not completed: {e}")),
                }
            }
            HostEvent::PermissionCancelled { request_id } => {
                let now = self.clock.monotonic();
                match self.manager.decline(request_id, now, timers) {
                    Ok(plugin) => self.answered(&plugin),
                    Err(e) => log(&*self.logger, None, &format!("install not cancelled: {e}")),
                }
            }
            HostEvent::AppearanceChanged(appearance) => {
                self.reduce_motion = appearance.reduce_motion;
                let preferences = Preferences::from(&appearance);
                if &preferences != self.manager.preferences() {
                    let value = serde_json::to_value(&preferences).unwrap_or(Json::Null);
                    self.manager
                        .lifecycle()
                        .broadcast("onPreferencesChange", &value);
                    self.manager.set_preferences(preferences);
                }
            }
        }
        Vec::new()
    }

    fn timer(&mut self, timer: TimerId, timers: &dyn Scheduler) -> Vec<Effect> {
        if self.notches.armed(timer) {
            self.step(|notches, context| notches.fire(timer, context, timers));
        } else if let Some(effects) =
            self.manager
                .on_timer(timer, &mut self.permissions, self.clock.monotonic(), timers)
        {
            return effects;
        } else if let Some(staged) = self.stage.on_timer(timer, self.clock.monotonic()) {
            self.staged(staged, timers);
        }
        Vec::new()
    }

    /// Carries out what the lifecycle asks, through the manager.
    fn apply(&mut self, effects: Vec<Effect>, timers: &dyn Scheduler) {
        let now = self.clock.monotonic();
        for effect in effects {
            match effect {
                Effect::Port(call) => self.calls.push(call),
                Effect::Loaded(plugin) => {
                    self.updating_afresh.remove(&plugin);
                    self.add(plugin);
                }
                Effect::Ready(plugin) => self.ready(&plugin),
                Effect::Rendered(frame) => self.rendered(frame, timers),
                Effect::Notch { plugin, call } => {
                    let staged = self.stage.serve(&plugin, call, now, timers);
                    self.staged(staged, timers);
                }
                // Its new copy is starting: a hot reload, an update unless it turned that off.
                Effect::Stopped(plugin)
                    if self.manager.lifecycle().is_running(&plugin)
                        && !self.updating_afresh.contains(&plugin) =>
                {
                    self.stage.replaced(&plugin);
                }
                Effect::Stopped(plugin)
                | Effect::Suspended(plugin)
                | Effect::Crashed { plugin, .. } => self.gone(&plugin, timers),
            }
        }
    }

    /// Puts a plugin whose bundle loaded on the stage, before its `onLoad` can call `notch.*`.
    /// Its page comes with its first frame. A side-loaded plugin loads only as a new build (it
    /// isn't restarted after a crash), which starts afresh, so a hot reload may alert again.
    fn add(&mut self, id: String) {
        if self.manager.is_side_loaded(&id) {
            self.stage.forget(&id);
        }
        let manifest = self
            .manager
            .manifest(&id)
            .expect("a plugin loads from the manifest it started with");
        let may_alert = self
            .permissions
            .granted(&id)
            .contains(&Permission::NotchAlert);
        self.stage.add(presentation::Plugin {
            category: manifest.category(),
            presentation: manifest.presentation(),
            has_page: false,
            may_alert,
            id,
        });
    }

    /// A plugin stopped: the machines hear it while its page still shows, then the panel moves
    /// on to the next page, if it stays open.
    fn gone(&mut self, plugin: &str, timers: &dyn Scheduler) {
        let next = page_after(&self.stage.registry().pages(), plugin);
        let staged = self.stage.gone(plugin);
        self.staged(staged, timers);
        if self.uninstalling.remove(plugin) {
            self.stage.forget(plugin);
        }
        self.left_page(plugin, next);
    }

    /// A frame reached the stage. A new copy's first frame without the `expanded` slot takes its
    /// old copy's page away, which then goes as a stopped plugin's does.
    fn rendered(&mut self, frame: RenderFrame, timers: &dyn Scheduler) {
        let plugin = frame.plugin.clone();
        let next = page_after(&self.stage.registry().pages(), &plugin);
        self.stage.rendered(frame, self.clock.monotonic(), timers);
        let pages = self.stage.registry().pages();
        if self.page.as_deref() == Some(&plugin) && !pages.contains(&plugin.as_str()) {
            self.machine(&Event::PluginGone(plugin.clone()), timers);
            self.left_page(&plugin, next);
        }
    }

    /// `plugin`'s page went: the panel shows `next` if it is still open.
    fn left_page(&mut self, plugin: &str, next: Option<String>) {
        if self.page.as_deref() == Some(plugin) {
            self.page = next.filter(|_| self.primary().is_some_and(|n| is_open(n.state)));
            self.show();
        }
    }

    fn staged(&mut self, staged: Staged, timers: &dyn Scheduler) {
        self.calls.extend(staged.calls);
        for (plugin, reply) in staged.replies {
            self.manager.lifecycle().reply(&plugin, reply);
        }
        for event in staged.events {
            self.machine(&event, timers);
        }
        if let Some(alert) = staged.alert {
            self.page = Some(alert.plugin);
            self.machine(&Event::Alert(alert.duration), timers);
        }
    }

    /// The arrow keys turn the open panel's page (§9.2).
    fn turn_page(&mut self, key: Key) {
        let pages = self.stage.registry().pages();
        let at = pages.iter().position(|p| Some(*p) == self.page.as_deref());
        let turned = match (key, at) {
            (Key::Left, Some(at)) => at.checked_sub(1),
            (Key::Right, Some(at)) => Some(at + 1),
            _ => None,
        };
        if let Some(page) = turned.and_then(|i| pages.get(i)) {
            let page = (*page).to_owned();
            self.select_page(&page);
        }
    }

    /// Shows `plugin`'s page in the panel showing a page, if it is one of the pages (§9.2): its
    /// page dot was clicked, or an arrow key turned to it.
    fn select_page(&mut self, plugin: &str) {
        if self.page.is_some() && self.stage.registry().pages().contains(&plugin) {
            self.page = Some(plugin.to_owned());
            self.show();
        }
    }

    fn machine(&mut self, event: &Event, timers: &dyn Scheduler) {
        self.step(|notches, context| notches.handle(event, context, timers));
    }

    /// Runs one machine step with the stage's pages and the visible page in its context, then
    /// shows the stage the result.
    fn step(&mut self, run: impl FnOnce(&mut Notches, &Context) -> Vec<(DisplayId, Animation)>) {
        let context = Context {
            reduce_motion: self.reduce_motion,
            ..context(&self.stage, self.page.as_deref(), self.settings.current())
        };
        let presented = run(&mut self.notches, &context);
        self.presented.extend(presented);
        self.show();
    }

    /// Settles the page for the notch's new state and tells the stage. A panel that opens shows
    /// the opening page (an alert sets its own first); one at rest shows none. With no notch the
    /// stage sees it hidden.
    fn show(&mut self) {
        let hidden = Notch {
            state: NotchState::Hidden,
            ..Notch::default()
        };
        let notch = self.primary().unwrap_or(hidden);
        self.page = match notch.state {
            NotchState::Expanding { .. } | NotchState::Expanded { .. } => self
                .page
                .take()
                .or_else(|| self.stage.registry().opening_page().map(str::to_owned)),
            NotchState::Collapsing => self.page.take(),
            NotchState::Hidden | NotchState::Idle | NotchState::Peek => None,
        };
        self.stage.show(notch, self.page.clone());
    }

    fn display(&self, id: &DisplayId) -> &DisplayInfo {
        self.displays
            .iter()
            .find(|d| d.id() == id)
            .expect("every notch is on a display the host listed")
    }

    /// Starts installing the package in `file`: the user is asked for its permissions, and the
    /// install completes with their [`HostEvent::PermissionDecision`], or is cancelled when the
    /// prompt's deadline passes on `timers`, which must be the actor's scheduler.
    pub fn install(
        &mut self,
        file: &mut dyn Read,
        timers: &dyn Scheduler,
    ) -> Result<(), InstallError> {
        let now = self.clock.monotonic();
        self.manager.install(file, &self.permissions, now, timers)
    }

    /// Checks installed plugins' update feeds now (§13.6): the host's Check for Plugin
    /// Updates…, which a notice answers once every plugin is checked.
    pub fn check_updates(&mut self, timers: &dyn Scheduler) -> Vec<HostCall> {
        let effects = self.manager.check_updates(true);
        self.carry_out(effects, timers)
    }

    /// Opens the in-app store (ADR 0032 §8): its catalog is fetched unless one still fresh is
    /// shown.
    pub fn open_store(&mut self) {
        self.manager.open_store(self.clock.wall());
    }

    /// Shows the store's listings with `text`, in `category` when given.
    pub fn search_store(&mut self, text: String, category: Option<String>) {
        self.manager.search_store(text, category);
    }

    /// Starts installing `plugin` from the store: its package is downloaded, then the user is
    /// asked for its permissions as for [`Self::install`].
    pub fn install_from_store(&mut self, plugin: &str) -> Result<(), StoreError> {
        self.manager.install_from_store(plugin)
    }

    /// Opens the marketplace's page that buys `plugin` for this device, or (`restore`) the page
    /// that activates this device for a license bought before (ADR 0033 §4); nothing for a plugin
    /// that isn't paid, nor for a guest app's, which its app opens (NOT-540).
    pub fn open_license(
        &mut self,
        plugin: &str,
        restore: bool,
        timers: &dyn Scheduler,
    ) -> Vec<HostCall> {
        let page = self.manager.open_license(plugin, restore, timers);
        page.map(HostCall::Open).into_iter().collect()
    }

    /// Carries on with an update check's `answer`, which the core's `post` handed back.
    pub fn updated(&mut self, answer: Answer, timers: &dyn Scheduler) -> Vec<HostCall> {
        let now = self.clock.monotonic();
        let wall = self.clock.wall();
        let effects = self
            .manager
            .updated(answer, &mut self.permissions, now, wall, timers);
        self.carry_out(effects, timers)
    }

    /// Offers a plugin the app bundles (spec §15.6) the first time `offered` hasn't seen its
    /// version, as [`bundled::wanted`] decides: the user is asked for its permissions as for any
    /// install, and the version is remembered in `offered` once they answer, so one declined isn't
    /// offered again, while one left unanswered is. A package or a store that can't be read, or an
    /// install refused, is logged, and offered again next time. `again` offers it whenever it isn't
    /// installed nor asked for already, declined or not: a standalone app's one plugin (spec §15.8),
    /// which updates with the app, so its feed isn't checked.
    pub fn install_bundled(
        &mut self,
        package: &[u8],
        offered: Arc<dyn KvStore>,
        again: bool,
        timers: &dyn Scheduler,
    ) {
        if let Err(e) = self.offer_bundled(package, offered, again, timers) {
            let message = format!("bundled plugin not installed: {e}");
            log(&*self.logger, None, &message);
        }
    }

    fn offer_bundled(
        &mut self,
        package: &[u8],
        offered: Arc<dyn KvStore>,
        again: bool,
        timers: &dyn Scheduler,
    ) -> Result<(), String> {
        let read = read_package_file(&mut &*package).map_err(|e| e.to_string())?;
        let (manifest, _) = Manifest::parse(&read.manifest).map_err(|e| e.to_string())?;
        let (plugin, version) = (manifest.id(), manifest.version());
        if again {
            self.manager.updates_with_app(plugin);
        }
        let entries = offered.load().map_err(|e| e.to_string())?;
        let last = entries
            .get(plugin)
            .and_then(Json::as_str)
            .and_then(|last| Version::parse(last).ok());
        let installed = self.manager.installed_version(plugin);
        let again = again && installed.is_none();
        if again && self.manager.is_asking(plugin) {
            return Ok(());
        }
        if !again && !bundled::is_new(version, last.as_ref()) {
            return Ok(());
        }
        if again || bundled::wanted(last.as_ref(), installed, version) {
            self.install(&mut &*package, timers)
                .map_err(|e| e.to_string())?;
            let asked = (version.clone(), offered);
            self.offering.insert(plugin.to_owned(), asked);
        } else {
            self.remember(plugin, version, &*offered);
        }
        Ok(())
    }

    /// The user answered an install prompt for `plugin`: a bundled version offered is remembered.
    // Keyed by plugin: an install of the same plugin the user opened meanwhile answers it too.
    fn answered(&mut self, plugin: &str) {
        if let Some((version, offered)) = self.offering.remove(plugin) {
            self.remember(plugin, &version, &*offered);
        }
    }

    /// Records `version` of the bundled `plugin` as offered; a store that fails is logged.
    fn remember(&self, plugin: &str, version: &Version, offered: &dyn KvStore) {
        let remembered = offered.load().and_then(|mut entries| {
            entries.insert(plugin.to_owned(), json!(version.to_string()));
            offered.flush(&entries)
        });
        if let Err(e) = remembered {
            let message = format!("bundled {plugin} {version} not remembered: {e}");
            log(&*self.logger, Some(plugin), &message);
        }
    }

    /// Enables `plugin` and starts it, or re-enables it after crashes; see [`Manager::enable`].
    pub fn enable(
        &mut self,
        plugin: &str,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, ManagerError> {
        let effects = self.manager.enable(plugin, &mut self.permissions, timers)?;
        Ok(self.carry_out(effects, timers))
    }

    /// Disables `plugin` and stops it; it leaves the stage once stopped.
    pub fn disable(
        &mut self,
        plugin: &str,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, ManagerError> {
        let effects = self
            .manager
            .disable(plugin, &mut self.permissions, timers)?;
        Ok(self.carry_out(effects, timers))
    }

    /// Applies a setting the user changed (NOT-145): it is checked and saved, and what the
    /// notch shows follows at once. The compact width, appearance and full-screen hiding are read
    /// as they are used; the priority order and display choice are kept, so they are applied here.
    pub fn set(
        &mut self,
        setting: Setting,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, String> {
        match self.settings.set(setting)? {
            None => return Ok(Vec::new()),
            Some(Setting::PriorityOrder(order)) => self.stage.set_user_order(order),
            Some(Setting::Display(_)) => {
                let displays = HostEvent::DisplaysChanged(self.displays.clone());
                self.host_event(displays, timers);
            }
            Some(_) => {}
        }
        Ok(self.finish(timers))
    }

    /// Runs `code` in developer mode without installing it (spec §13.4, §16); see
    /// [`Manager::side_load`].
    pub fn side_load(
        &mut self,
        code: Code,
        assets: BTreeMap<String, Vec<u8>>,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, SideLoadError> {
        let effects = self
            .manager
            .side_load(code, assets, &mut self.permissions, timers)?;
        Ok(self.carry_out(effects, timers))
    }

    /// Runs a guest app's plugin, or updates it; see [`Manager::host_guest`].
    pub fn host_guest(
        &mut self,
        guest: Guest,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, SideLoadError> {
        let effects = self
            .manager
            .host_guest(guest, &mut self.permissions, timers)?;
        Ok(self.carry_out(effects, timers))
    }

    /// Stops a guest app's plugin; see [`Manager::drop_guest`].
    pub fn drop_guest(
        &mut self,
        plugin: &str,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, SideLoadError> {
        let effects = self
            .manager
            .drop_guest(plugin, &mut self.permissions, timers)?;
        Ok(self.carry_out(effects, timers))
    }

    /// Holds every plugin or lets them run again; see [`Manager::hold`].
    pub fn hold(&mut self, held: bool, timers: &dyn Scheduler) -> Vec<HostCall> {
        let effects = self.manager.hold(held, &mut self.permissions, timers);
        self.carry_out(effects, timers)
    }

    /// Stops every guest app's plugin: the host yields (spec §15.8).
    pub fn drop_guests(&mut self, timers: &dyn Scheduler) -> Vec<HostCall> {
        let mut effects = Vec::new();
        for plugin in self.manager.guests() {
            let dropped = self
                .manager
                .drop_guest(&plugin, &mut self.permissions, timers);
            effects.extend(dropped.expect("a guest the manager listed"));
        }
        self.carry_out(effects, timers)
    }

    /// Hot-reloads a side-loaded plugin; see [`Manager::reload`].
    pub fn reload(
        &mut self,
        code: Code,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, SideLoadError> {
        let effects = self.manager.reload(code, &mut self.permissions, timers)?;
        Ok(self.carry_out(effects, timers))
    }

    /// Side-loads `code` with its package images, or reloads it; see [`Manager::load_dev`].
    pub fn load_dev(
        &mut self,
        code: Code,
        assets: BTreeMap<String, Vec<u8>>,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, SideLoadError> {
        let effects = self
            .manager
            .load_dev(code, assets, &mut self.permissions, timers)?;
        Ok(self.carry_out(effects, timers))
    }

    /// Side-loads `code` as [`Driver::load_dev`] does, as a hot restart: the new copy starts
    /// without the keyed stores and component state the last one kept (ADR 0029).
    pub fn restart_dev(
        &mut self,
        code: Code,
        assets: BTreeMap<String, Vec<u8>>,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, SideLoadError> {
        let manifest: Json = serde_json::from_str(&code.manifest).unwrap_or_default();
        let id = manifest["id"].as_str().unwrap_or_default().to_owned();
        let calls = self.load_dev(code, assets, timers)?;
        // It loaded, so its manifest had an id; its new copy loads later, once the old one stopped.
        self.manager.lifecycle().start_fresh(&id);
        Ok(calls)
    }

    /// Stops a side-loaded plugin; see [`Manager::unload`].
    pub fn unload(
        &mut self,
        plugin: &str,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, SideLoadError> {
        let effects = self.manager.unload(plugin, &mut self.permissions, timers)?;
        Ok(self.carry_out(effects, timers))
    }

    /// Uninstalls `plugin`; see [`Manager::uninstall`]. An install of it later starts afresh on
    /// the stage, with no frame or alert rate carried over, not even those of its `onUnload`.
    pub fn uninstall(
        &mut self,
        plugin: &str,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, ManagerError> {
        let effects = self
            .manager
            .uninstall(plugin, &mut self.permissions, timers)?;
        // Forgotten once gone: `onUnload` may still render or alert until then.
        let running = self.manager.lifecycle().is_running(plugin);
        if running {
            self.uninstalling.insert(plugin.to_owned());
        }
        let calls = self.carry_out(effects, timers);
        if !running {
            self.stage.forget(plugin);
        }
        Ok(calls)
    }

    /// Replaces what the user granted `plugin`, from Settings or a test; see [`Manager::grant`].
    /// `notch.alert` reaches the stage at once, so a queued alert of a plugin that lost it
    /// resolves `false`; one already showing finishes.
    pub fn grant(
        &mut self,
        plugin: &str,
        granted: Vec<Permission>,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, RegistryError> {
        let may_alert = granted.contains(&Permission::NotchAlert);
        self.manager.grant(plugin, granted, &mut self.permissions)?;
        self.stage.set_may_alert(plugin, may_alert);
        Ok(self.finish(timers))
    }

    /// Stores `plugin`'s license token, or a guest app's plugin's that its app sent; see
    /// [`Manager::set_license`].
    pub fn set_license(
        &mut self,
        plugin: &str,
        token: Option<String>,
        timers: &dyn Scheduler,
    ) -> Result<Vec<HostCall>, ManagerError> {
        let effects = (self.manager).set_license(plugin, token, &mut self.permissions, timers)?;
        Ok(self.carry_out(effects, timers))
    }

    fn carry_out(&mut self, effects: Vec<Effect>, timers: &dyn Scheduler) -> Vec<HostCall> {
        self.apply(effects, timers);
        self.finish(timers)
    }

    fn primary(&self) -> Option<Notch> {
        self.notches.primary().map(|(_, notch)| notch)
    }

    /// After an input: alerts, then what plugins and hosts must hear of it.
    fn finish(&mut self, timers: &dyn Scheduler) -> Vec<HostCall> {
        let tick = self.stage.tick(self.clock.monotonic());
        self.staged(tick, timers);
        self.tell_visible();
        self.tell_state();
        self.draw();
        if let Some(sent) = &mut self.arbitrated {
            let arbitration = self.stage.arbitration();
            if sent.as_ref() != Some(&arbitration) {
                *sent = Some(arbitration.clone());
                self.calls.push(HostCall::Arbitration(arbitration));
            }
        }
        self.presented.clear();
        std::mem::take(&mut self.calls)
    }

    /// Mounts, unmounts, `onExpand` and `onCollapse` for what became visible (§9.5).
    fn tell_visible(&mut self) {
        let state = self.primary().unwrap_or_default().state;
        let owner = self.stage.registry().compact_owner();
        let after = Visible::of(state, owner, self.page.as_deref());
        let (compact, page) = &self.visible;
        let before = Visible {
            compact: compact.as_deref(),
            page: page.as_deref(),
        };
        let calls = presentation::lifecycle(before, after);
        self.visible = (
            after.compact.map(str::to_owned),
            after.page.map(str::to_owned),
        );
        self.call_hooks(calls);
    }

    /// A plugin whose `onLoad` finished hears, as if it had just been shown, what of it the notch
    /// shows: a new copy in its place (§9) missed it, and hooks sent while it loaded were dropped.
    fn ready(&mut self, plugin: &str) {
        let (compact, page) = &self.visible;
        let after = Visible {
            compact: compact.as_deref(),
            page: page.as_deref(),
        };
        let before = Visible {
            compact: after.compact.filter(|owner| *owner != plugin),
            page: after.page.filter(|owner| *owner != plugin),
        };
        let calls = presentation::lifecycle(before, after);
        self.call_hooks(calls);
    }

    fn call_hooks(&mut self, calls: Vec<Call>) {
        let lifecycle = self.manager.lifecycle();
        for call in calls {
            let (plugin, method, args) = match call {
                Call::Mount(plugin, slot) => (plugin, "mount", vec![json!(slot)]),
                Call::Unmount(plugin, slot) => (plugin, "unmount", vec![json!(slot)]),
                Call::Expand(plugin) => (plugin, "onExpand", Vec::new()),
                Call::Collapse(plugin) => (plugin, "onCollapse", Vec::new()),
            };
            lifecycle.call_hook(&plugin, method, args);
        }
    }

    /// `onStateChange` and `onDisplayChange` for every running plugin, and the load info of
    /// later starts, when the primary notch's public state or display changed.
    fn tell_state(&mut self) {
        let Some((id, notch)) = self.notches.primary() else {
            return;
        };
        let state = notch.state.public();
        let display = self.display(id).clone();
        let lifecycle = self.manager.lifecycle();
        if state != self.told.0 {
            lifecycle.broadcast("onStateChange", &json!(state));
        }
        if self.told.1.as_ref() != Some(&display) {
            let value = serde_json::to_value(&display).unwrap_or(Json::Null);
            lifecycle.broadcast("onDisplayChange", &value);
        }
        if (state, Some(&display)) != (self.told.0, self.told.1.as_ref()) {
            self.manager.set_surroundings(state, display.clone());
            self.told = (state, Some(display));
        }
    }

    /// A state frame for each notch whose state, frame or look changed: with the animation its
    /// machine presented, or a spring for a resize or a new look. Each display that lost its notch
    /// gets a hidden frame first.
    fn draw(&mut self) {
        // A display that lost its notch is told first, with a hidden frame, and forgotten, so a
        // notch coming back to it is drawn afresh.
        let (drawn, left) = std::mem::take(&mut self.drawn)
            .into_iter()
            .partition(|(id, _)| self.notches.notch(id).is_some());
        self.drawn = drawn;
        for (_, mut frame) in left {
            frame.seq = self.stage.stamp();
            frame.state = NotchState::Hidden;
            frame.animation = Animation::None;
            frame.visible = VisiblePlugins::default();
            self.calls.push(HostCall::ApplyState(frame));
        }
        let settings = self.settings.current();
        let owner = self.stage.registry().compact_owner().map(str::to_owned);
        for (id, notch) in self.notches.all() {
            let (frame, appearance) = self.stage.shape(self.display(id), notch.state, settings);
            // Only the primary notch's panel can be open, so the page shows on it alone.
            let shown = Visible::of(notch.state, owner.as_deref(), self.page.as_deref());
            let pages = match shown.page {
                Some(_) => self.stage.registry().pages(),
                None => Vec::new(),
            };
            let visible = VisiblePlugins {
                compact: shown.compact.map(str::to_owned),
                page: shown.page.map(str::to_owned),
                pages: pages.into_iter().map(str::to_owned).collect(),
            };
            let same = self.drawn.get(id).is_some_and(|drawn| {
                (drawn.state, drawn.frame, &drawn.appearance, &drawn.visible)
                    == (notch.state, frame, &appearance, &visible)
            });
            if same {
                continue;
            }
            let presented = self.presented.iter().rev().find(|(d, _)| d == id);
            let resize = if self.reduce_motion {
                Animation::CrossFade
            } else {
                Animation::Spring(appearance.spring.unwrap_or_default())
            };
            let animation = presented.map_or(resize, |(_, animation)| *animation);
            let state = StateFrame {
                seq: self.stage.stamp(),
                state: notch.state,
                display: id.clone(),
                frame,
                animation,
                appearance,
                visible,
            };
            self.drawn.insert(id.clone(), state.clone());
            self.calls.push(HostCall::ApplyState(state));
        }
    }
}

impl Logic for Driver {
    fn handle(&mut self, input: Input, timers: &dyn Scheduler) -> Vec<HostCall> {
        let effects = match input {
            Input::Host(event) => self.host_event(event, timers),
            Input::Timer(timer) => self.timer(timer, timers),
            Input::Plugin(event) => {
                let permissions = &mut self.permissions;
                self.manager.on_event(event, permissions, timers)
            }
        };
        self.apply(effects, timers);
        self.finish(timers)
    }
}

/// The machines' context: the §8.2 timing, the stage's pages and the visible page.
fn context<'a>(stage: &Stage, page: Option<&'a str>, settings: &UserSettings) -> Context<'a> {
    Context {
        spring: stage.spring(&settings.appearance),
        has_pages: !stage.registry().pages().is_empty(),
        visible_plugin: page,
        hide_in_full_screen: settings.hide_in_full_screen,
        ..Context::default()
    }
}

/// The page after `gone` in `pages`, or else the one before it.
fn page_after(pages: &[&str], gone: &str) -> Option<String> {
    let at = pages.iter().position(|p| *p == gone)?;
    let next = pages.get(at + 1).or_else(|| pages.get(at.checked_sub(1)?));
    next.map(|p| (*p).to_owned())
}

fn is_open(state: NotchState) -> bool {
    matches!(
        state,
        NotchState::Expanding { .. } | NotchState::Expanded { .. }
    )
}

fn log(logger: &dyn Logger, plugin: Option<&str>, message: &str) {
    logger.log(&Record {
        level: Level::Error,
        plugin,
        message,
        fields: &[],
    });
}
