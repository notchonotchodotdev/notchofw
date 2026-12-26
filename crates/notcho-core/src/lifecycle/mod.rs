//! The plugin lifecycle (spec §13.2, §12.3): starts and stops sandboxes, restarts crashed ones
//! with backoff, suspends ones that keep running over their CPU time, and routes what each plugin
//! sends: frames to presentation, host calls through [`services::serve`]. Sandboxes answer on
//! their own threads; their answers reach the actor as [`PluginEvent`]s through its inbox.

mod crashes;
mod network;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use notcho_protocol::bridge::{HostCall as PluginCall, HostError, HostErrorName, HostOutcome};
use notcho_protocol::bridge::{HostReply, LoadInfo, Preferences};
use notcho_protocol::event::{RequestId, UiEvent};
use notcho_protocol::frame::{RenderFrame, Seq};
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::permission::Permission;
use notcho_protocol::state::PublicState;
use notcho_protocol::tree::{Mode, Node, Slot};
use serde_json::{Map, Value as Json, json};

pub use crate::installer::UNLOAD_TIMEOUT;
pub use crashes::{BACKOFF, CRASH_WINDOW, Crashes};

use crate::clock::Clock;
use crate::host::{HostCall, HostNotice, Severity};
use crate::installer::PluginFiles;
use crate::kv::KvStore;
use crate::l10n::{self, Message};
use crate::log::{Level, Logger, Record};
use crate::network::{
    Exchange, Fetcher, HttpError, HttpResponse, IMAGE_CACHE_BYTES, Image, ImageError, Images,
    Purpose, Scope, ThreadDecoder,
};
use crate::permissions::Permissions;
use crate::sandbox::{Answered, JobError, Load, Outbound, Sandbox, ScriptEngine, Strikes, cut};
use crate::scheduler::{Scheduler, TimerId};
use crate::services::clipboard::{Answer, Clipboard};
use crate::services::storage::Storage;
use crate::services::{self, Served};

/// How long a plugin's load and `onLoad` together may take before it counts as a crash.
pub const LOAD_TIMEOUT: Duration = Duration::from_secs(5);

/// What a plugin's sandbox sent, tagged with the start it came from: one from an earlier start
/// (a sandbox since stopped or restarted) is ignored.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginEvent {
    pub plugin: String,
    pub generation: u32,
    pub sent: Sent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Sent {
    /// The bundle's load finished.
    Loaded(Result<(), JobError>),
    /// A call into the definition answered.
    Answered(Job, Result<Json, JobError>),
    /// The plugin sent this unasked.
    Outbound(Outbound),
    /// One of the network's exchanges answered. It finds its fetch itself, so the event's plugin
    /// and generation are left empty.
    Fetched(Exchange, Result<HttpResponse, HttpError>),
    /// The decoder finished the plugin's image from this src, off the actor thread.
    Decoded(String, Result<Image, ImageError>),
}

/// The calls into a plugin's definition the lifecycle waits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    OnLoad,
    OnUnload,
    Dispatch,
    /// A call the core makes as the notch changes: `onExpand`, `onStateChange`, ….
    Hook,
}

/// Where the lifecycle posts what sandboxes send; the actor's [`crate::actor::Mailbox`].
pub type Post = Arc<dyn Fn(PluginEvent) + Send + Sync>;

/// What a plugin is started with.
#[derive(Clone)]
pub struct Start {
    pub load: Load,
    /// Its store; `None` when the manifest doesn't declare `storage`.
    pub store: Option<Arc<dyn KvStore>>,
    /// Where its package images (`Image` srcs under `assets/`) are read: the installed files.
    /// `None` for a side-load, which carries no assets yet (NOT-294).
    pub assets: Option<Arc<dyn PluginFiles>>,
    /// Its load info; the lifecycle sets `generation` and `storage`.
    pub info: LoadInfo,
    /// How strictly its frames are checked.
    pub mode: Mode,
    /// Where its `fetch` may reach: its manifest's hosts, and developer mode for side-loaded ones.
    pub network: Scope,
}

/// What the lifecycle asks of the rest of the core.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "effects are handled as soon as they are returned"
)]
pub enum Effect {
    /// The plugin's bundle loaded, at its start and at each restart, before its `onLoad` runs.
    Loaded(String),
    /// The plugin's `onLoad` finished: it hears hooks from now on, those it missed while loading
    /// dropped.
    Ready(String),
    /// A host port call: a notice, or a service's effect (clipboard, open a URL).
    Port(HostCall),
    /// A frame the plugin rendered, checked, for `presentation::Stage::rendered`, which numbers it.
    Rendered(RenderFrame),
    /// A `notch.*` call that passed the permission check, for `presentation::Stage::serve`; its
    /// answer goes back through [`Lifecycle::reply`].
    Notch { plugin: String, call: PluginCall },
    /// The plugin stopped as asked, e.g. for `Uninstaller::unloaded`.
    Stopped(String),
    /// The plugin crashed and stopped. It restarts after its backoff unless `disabled` (3 crashes
    /// in 5 minutes), which `Registry::crashed` records with `error`, or in developer mode.
    Crashed {
        plugin: String,
        error: String,
        disabled: bool,
    },
    /// The plugin ran over its CPU time 3 times in a minute and stopped until it is started again.
    Suspended(String),
}

/// A started plugin: kept from the user's start until it stops, across crash restarts.
struct Plugin {
    start: Start,
    crashes: Crashes,
    strikes: Strikes,
    errors: Errors,
    /// The backoff timer while it waits to restart.
    restart: Option<TimerId>,
}

/// A plugin's running sandbox.
struct Live {
    generation: u32,
    phase: Phase,
    sandbox: Box<dyn Sandbox>,
    storage: Option<Storage>,
    /// The handler ids in the latest tree it rendered for each slot, which UI events refer to.
    handlers: BTreeMap<Slot, Vec<String>>,
    /// The grants it was last told of, at load or by `onPermissionsChange`.
    granted: Vec<Permission>,
    /// The revision of the last frame it rendered in this run; each must be above it.
    revision: Option<u64>,
}

impl Live {
    /// Whether this sandbox made `handler` and it is in a tree the plugin last rendered. The SDK
    /// names handlers `<generation>.<n>`, so a plugin can't claim another's.
    fn owns(&self, handler: &str) -> bool {
        let prefix = format!("{}.", self.generation);
        handler.starts_with(&prefix) && self.handlers.values().flatten().any(|h| h == handler)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Loading and in `onLoad`, until this deadline.
    Loading(TimerId),
    Running,
    /// In `onUnload`, until this deadline.
    Unloading(TimerId),
}

pub struct Lifecycle {
    engine: Arc<dyn ScriptEngine>,
    post: Post,
    clock: Arc<dyn Clock>,
    logger: Arc<dyn Logger>,
    clipboard: Clipboard,
    /// Serves `fetch`, once [`Lifecycle::with_network`] wires it, and the images in frames.
    fetcher: Option<Fetcher<Purpose>>,
    /// The images in plugins' frames, loaded through the fetcher.
    images: Images,
    /// The last start's generation, shared with [`Lifecycle::with_generations`]'s owner.
    generations: Arc<AtomicU32>,
    plugins: BTreeMap<String, Plugin>,
    live: BTreeMap<String, Live>,
    /// The keyed stores' values each plugin's last `onUnload` answered, for its next load.
    kept: BTreeMap<String, Map<String, Json>>,
    /// The plugins whose next load is a hot restart, which gets none of them (ADR 0029).
    fresh: BTreeSet<String>,
}

impl Lifecycle {
    pub fn new(
        engine: Arc<dyn ScriptEngine>,
        post: Post,
        clock: Arc<dyn Clock>,
        logger: Arc<dyn Logger>,
    ) -> Self {
        Self {
            engine,
            post,
            clock,
            logger,
            clipboard: Clipboard::default(),
            fetcher: None,
            images: Images::new(IMAGE_CACHE_BYTES, ThreadDecoder::shared()),
            generations: Arc::default(),
            plugins: BTreeMap::new(),
            live: BTreeMap::new(),
            kept: BTreeMap::new(),
            fresh: BTreeSet::new(),
        }
    }

    /// Numbers starts on `generations`, which the composition root keeps: a lifecycle rebuilt
    /// after a core crash carries on, so what the crashed core's sandboxes still post is ignored.
    #[must_use]
    pub fn with_generations(mut self, generations: Arc<AtomicU32>) -> Self {
        self.generations = generations;
        self
    }

    /// Whether `plugin` has a sandbox (loading, running or unloading).
    pub fn is_running(&self, plugin: &str) -> bool {
        self.live.contains_key(plugin)
    }

    /// Makes `plugin`'s next load a hot restart: it starts without the keyed stores and component
    /// state its last copy kept (ADR 0029). Its persisted storage stays.
    pub fn start_fresh(&mut self, plugin: &str) {
        self.fresh.insert(plugin.to_owned());
    }

    /// `plugin`'s store while it runs; `None` when it isn't running or doesn't declare `storage`.
    pub fn storage(&mut self, plugin: &str) -> Option<&mut Storage> {
        self.live.get_mut(plugin)?.storage.as_mut()
    }

    /// Starts a plugin with fresh crash and strike counts. One already started is left as it is.
    pub fn start(&mut self, start: Start, timers: &dyn Scheduler) -> Vec<Effect> {
        let id = start.load.plugin.clone();
        if self.plugins.contains_key(&id) {
            return Vec::new();
        }
        let plugin = Plugin {
            start,
            crashes: Crashes::default(),
            strikes: Strikes::default(),
            errors: Errors::default(),
            restart: None,
        };
        self.plugins.insert(id.clone(), plugin);
        self.launch(&id, timers)
    }

    /// Stops `plugin`: a running one gets its `onUnload` first, cut off after [`UNLOAD_TIMEOUT`];
    /// one loading or waiting to restart stops at once. [`Effect::Stopped`] says when it is done.
    pub fn stop(&mut self, plugin: &str, timers: &dyn Scheduler) -> Vec<Effect> {
        match self.live.get_mut(plugin) {
            Some(live) if live.phase == Phase::Running => {
                live.phase = Phase::Unloading(timers.set_timeout(UNLOAD_TIMEOUT));
                let answered = answered(&self.post, plugin, live.generation, Job::OnUnload);
                live.sandbox
                    .call("onUnload".to_owned(), Vec::new(), answered);
                Vec::new()
            }
            Some(live) if matches!(live.phase, Phase::Unloading(_)) => Vec::new(),
            _ if self.plugins.contains_key(plugin) => self.finish_stop(plugin, timers),
            _ => Vec::new(),
        }
    }

    /// Routes a UI event to the plugin whose latest tree holds its handler. One that matches no
    /// running plugin's tree (it stopped, restarted, or rendered that handler away) is dropped.
    pub fn on_ui_event(&mut self, event: &UiEvent, permissions: &mut Permissions) {
        let handler = event.handler.as_str();
        let owner = self.live.iter().find(|(_, live)| live.owns(handler));
        match owner.map(|(id, _)| id.clone()) {
            Some(plugin) => self.dispatch(&plugin, event, permissions),
            None => self.logger.log(&Record {
                level: Level::Debug,
                plugin: None,
                message: &format!("dropped a UI event for `{handler}`: no running tree has it"),
                fields: &[],
            }),
        }
    }

    /// The notch state and display every started plugin's next launch, a crash restart included,
    /// puts in its load info.
    pub fn set_surroundings(&mut self, state: PublicState, display: &DisplayInfo) {
        for plugin in self.plugins.values_mut() {
            plugin.start.info.state = state;
            plugin.start.info.display = display.clone();
        }
    }

    /// The preferences every started plugin's next launch, a crash restart included, reads.
    pub fn set_preferences(&mut self, preferences: &Preferences) {
        for plugin in self.plugins.values_mut() {
            plugin.start.info.preferences = preferences.clone();
        }
    }

    /// Calls a running plugin's `dispatch` with a UI event; its handler starts a user gesture.
    pub fn dispatch(&mut self, plugin: &str, event: &UiEvent, permissions: &mut Permissions) {
        let Some(live) = self.live.get(plugin).filter(|l| l.phase == Phase::Running) else {
            return;
        };
        permissions.user_gesture(plugin, self.clock.monotonic());
        // A UI event is plain data, so it is always JSON.
        let event = serde_json::to_value(event).unwrap_or_default();
        let answered = answered(&self.post, plugin, live.generation, Job::Dispatch);
        live.sandbox
            .call("dispatch".to_owned(), vec![event], answered);
    }

    /// Calls `method` on `plugin`'s definition if it is running; one loading or unloading misses it.
    pub fn call_hook(&self, plugin: &str, method: &str, args: Vec<Json>) {
        if let Some(live) = self.live.get(plugin).filter(|l| l.phase == Phase::Running) {
            let answered = answered(&self.post, plugin, live.generation, Job::Hook);
            live.sandbox.call(method.to_owned(), args, answered);
        }
    }

    /// Calls `method` with `arg` on every running plugin's definition.
    pub fn broadcast(&self, method: &str, arg: &Json) {
        for plugin in self.live.keys() {
            self.call_hook(plugin, method, vec![arg.clone()]);
        }
    }

    /// Tells a running `plugin` what it may now use, through its definition's
    /// `onPermissionsChange` (§13.1): the permissions it declares that the user granted, when they
    /// differ from what it last heard. One in `onLoad` hears once it finishes; one not running
    /// reads them in its next load info.
    pub fn tell_grants(&mut self, plugin: &str, permissions: &Permissions) {
        let Some(live) = self
            .live
            .get_mut(plugin)
            .filter(|l| l.phase == Phase::Running)
        else {
            return;
        };
        let granted = usable(&self.plugins[plugin].start, permissions);
        if granted != live.granted {
            let answered = answered(&self.post, plugin, live.generation, Job::Hook);
            let args = vec![json!(granted)];
            live.sandbox
                .call("onPermissionsChange".to_owned(), args, answered);
            live.granted = granted;
        }
    }

    /// Answers `plugin`'s host call. A plugin that stopped meanwhile gets nothing.
    pub fn reply(&self, plugin: &str, reply: HostReply) {
        if let Some(live) = self.live.get(plugin) {
            reply_to(&*live.sandbox, reply);
        }
    }

    /// Fires every sandbox's overdue timers, on did-wake (ADR 0004).
    pub fn wake(&self) {
        for live in self.live.values() {
            live.sandbox.wake();
        }
    }

    /// The host's answer to a clipboard read. A plugin that stopped meanwhile gets nothing.
    pub fn on_clipboard_text(
        &mut self,
        request: RequestId,
        text: Option<String>,
        timers: &dyn Scheduler,
    ) {
        if let Some(answer) = self.clipboard.on_text(request, text, timers) {
            self.reply_answer(answer);
        }
    }

    /// Handles `timer` if it is the lifecycle's or a service's it drives; `None` if it isn't.
    pub fn on_timer(&mut self, timer: TimerId, timers: &dyn Scheduler) -> Option<Vec<Effect>> {
        let deadline = self.live.iter().find_map(|(id, live)| match live.phase {
            Phase::Loading(t) | Phase::Unloading(t) if t == timer => Some((id.clone(), live.phase)),
            _ => None,
        });
        if let Some((id, phase)) = deadline {
            return Some(match phase {
                Phase::Loading(_) => self.crash(&id, "onLoad didn't finish within 5 s", timers),
                _ => self.finish_stop(&id, timers),
            });
        }
        let restart = self.plugins.iter_mut().find_map(|(id, plugin)| {
            (plugin.restart == Some(timer)).then(|| {
                plugin.restart = None;
                id.clone()
            })
        });
        if let Some(id) = restart {
            return Some(self.launch(&id, timers));
        }
        let mut storages = self.live.values_mut().filter_map(|l| l.storage.as_mut());
        if storages.any(|storage| storage.on_timer(timer)) {
            return Some(Vec::new());
        }
        let answer = self.clipboard.on_timer(timer)?;
        self.reply_answer(answer);
        Some(Vec::new())
    }

    /// Handles what a sandbox sent.
    pub fn on_event(
        &mut self,
        event: PluginEvent,
        permissions: &Permissions,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        if let Sent::Fetched(exchange, result) = event.sent {
            return self.fetched(exchange, result, permissions);
        }
        // An earlier start's decode is dropped: its pixels may be from the old version's files.
        if let Sent::Decoded(src, result) = event.sent {
            let current = self.live.get(&event.plugin);
            if current.is_some_and(|l| l.generation == event.generation) {
                return self.decoded(&event.plugin, src, result);
            }
            return Vec::new();
        }
        let id = event.plugin.as_str();
        let Some(live) = self
            .live
            .get_mut(id)
            .filter(|l| l.generation == event.generation)
        else {
            return Vec::new();
        };
        match event.sent {
            Sent::Loaded(Ok(())) => {
                let plugin = &self.plugins[id];
                let mut info = plugin.start.info.clone();
                info.generation = live.generation;
                info.storage = live.storage.as_ref().map(Storage::snapshot);
                info.granted = usable(&plugin.start, permissions);
                // Only a hot reload carries them over: an installed copy starts from its initial values.
                let kept = self.kept.remove(id);
                let fresh = self.fresh.remove(id);
                info.stores = kept.filter(|_| !fresh && plugin.start.mode == Mode::Dev);
                live.granted.clone_from(&info.granted);
                let answered = answered(&self.post, id, live.generation, Job::OnLoad);
                live.sandbox.on_load(&info, answered);
                vec![Effect::Loaded(id.to_owned())]
            }
            Sent::Loaded(Err(error)) | Sent::Answered(Job::OnLoad, Err(error)) => {
                self.crash(id, &error.to_string(), timers)
            }
            Sent::Answered(Job::OnLoad, Ok(_)) => {
                let Phase::Loading(deadline) = live.phase else {
                    return Vec::new();
                };
                timers.cancel(deadline);
                live.phase = Phase::Running;
                self.tell_grants(id, permissions);
                vec![Effect::Ready(id.to_owned())]
            }
            Sent::Answered(Job::OnUnload, outcome) => {
                // Only a development copy's state is for a hot reload; an installed one's is dropped.
                if let Ok(Json::Object(stores)) = outcome
                    && self.plugins[id].start.mode == Mode::Dev
                {
                    self.kept.insert(id.to_owned(), stores);
                }
                self.finish_stop(id, timers)
            }
            // `Fetched` and `Decoded` were handled before the plugin was looked up.
            Sent::Answered(Job::Dispatch | Job::Hook, Ok(_))
            | Sent::Fetched(..)
            | Sent::Decoded(..) => Vec::new(),
            Sent::Answered(Job::Dispatch | Job::Hook, Err(error))
            | Sent::Outbound(Outbound::Failed(error)) => self.failed(id, error, timers),
            Sent::Outbound(Outbound::Render { frame, .. }) => {
                self.rendered(id, &frame, permissions)
            }
            Sent::Outbound(Outbound::Call {
                id: call,
                api,
                args,
            }) => {
                let call = PluginCall {
                    id: call,
                    api,
                    args,
                };
                self.serve(id, call, permissions, timers)
            }
        }
    }

    /// Starts `id`'s sandbox: its store loads first, so `onLoad` gets its snapshot.
    fn launch(&mut self, id: &str, timers: &dyn Scheduler) -> Vec<Effect> {
        let start = &self.plugins[id].start;
        let storage = match &start.store {
            None => None,
            Some(store) => match Storage::load(id, Arc::clone(store), Arc::clone(&self.logger)) {
                Ok(storage) => Some(storage),
                Err(error) => return self.crash(id, &error.to_string(), timers),
            },
        };
        let generation = self.generations.fetch_add(1, Ordering::Relaxed) + 1;
        let post = poster(&self.post, id, generation);
        let loaded = {
            let post = post.clone();
            Box::new(move |outcome| post(Sent::Loaded(outcome)))
        };
        let outbox = Box::new(move |message| post(Sent::Outbound(message)));
        let sandbox = self.engine.start(start.load.clone(), loaded, outbox);
        let live = Live {
            generation,
            phase: Phase::Loading(timers.set_timeout(LOAD_TIMEOUT)),
            sandbox,
            storage,
            handlers: BTreeMap::new(),
            granted: Vec::new(),
            revision: None,
        };
        self.live.insert(id.to_owned(), live);
        Vec::new()
    }

    /// A job failed while the plugin runs.
    fn failed(&mut self, id: &str, error: JobError, timers: &dyn Scheduler) -> Vec<Effect> {
        match error {
            JobError::Interrupted | JobError::Refused => {
                let now = self.clock.monotonic();
                let plugin = self.plugins.get_mut(id).expect("a live plugin is started");
                if plugin.strikes.record(now) {
                    return self.suspend(id, timers);
                }
                // Each strike is told, as errors are: a refused render must not go unseen (T-1864).
                let text = plugin.errors.notice(now, &error.to_string());
                text.map_or_else(Vec::new, |text| {
                    vec![notice(
                        Severity::Warning,
                        id,
                        Message::new("plugin-interrupted"),
                        text,
                    )]
                })
            }
            error if error.stops_sandbox() => self.crash(id, &error.to_string(), timers),
            // The sandbox stopped earlier, and that crash was handled then.
            JobError::Crashed => Vec::new(),
            error => {
                let now = self.clock.monotonic();
                let plugin = self.plugins.get_mut(id).expect("a live plugin is started");
                let text = plugin.errors.notice(now, &error.to_string());
                text.map_or_else(Vec::new, |text| {
                    vec![notice(
                        Severity::Error,
                        id,
                        Message::new("plugin-failed"),
                        text,
                    )]
                })
            }
        }
    }

    /// Drops `id`'s sandbox now: its deadline is cancelled and its storage flushed, and hosts are
    /// told to forget its images into `effects`. Returns whether it was unloading, which a crash
    /// or suspension then simply finishes.
    fn halt(&mut self, id: &str, timers: &dyn Scheduler, effects: &mut Vec<Effect>) -> bool {
        let Some(mut live) = self.live.remove(id) else {
            return false;
        };
        effects.extend(self.unload_fetches(id));
        if let Phase::Loading(deadline) | Phase::Unloading(deadline) = live.phase {
            timers.cancel(deadline);
        }
        if let Some(storage) = &mut live.storage {
            storage.unload(timers);
        }
        matches!(live.phase, Phase::Unloading(_))
    }

    fn finish_stop(&mut self, id: &str, timers: &dyn Scheduler) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.halt(id, timers, &mut effects);
        if let Some(Plugin {
            restart: Some(timer),
            ..
        }) = self.plugins.remove(id)
        {
            timers.cancel(timer);
        }
        effects.push(Effect::Stopped(id.to_owned()));
        effects
    }

    fn crash(&mut self, id: &str, error: &str, timers: &dyn Scheduler) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.halt(id, timers, &mut effects) {
            effects.extend(self.finish_stop(id, timers));
            return effects;
        }
        let now = self.clock.monotonic();
        let plugin = self
            .plugins
            .get_mut(id)
            .expect("a crashed plugin is started");
        let developing = plugin.start.mode == Mode::Dev;
        let (message, disabled) = match plugin.crashes.record(now) {
            // The developer reloads a fixed build; restarting the broken one would only repeat it.
            _ if developing => {
                self.plugins.remove(id);
                (Message::new("plugin-crashed-dev"), false)
            }
            Some(delay) => {
                plugin.restart = Some(timers.set_timeout(delay));
                let secs = delay.as_secs();
                let message = Message::new("plugin-crashed-restarting").arg("seconds", secs);
                (message, false)
            }
            None => {
                self.plugins.remove(id);
                (Message::new("plugin-crashed-disabled"), true)
            }
        };
        effects.extend([
            plugin_notice(
                Severity::Error,
                id,
                message.arg("plugin", id).arg("error", error),
            ),
            Effect::Crashed {
                plugin: id.to_owned(),
                error: error.to_owned(),
                disabled,
            },
        ]);
        effects
    }

    fn suspend(&mut self, id: &str, timers: &dyn Scheduler) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.halt(id, timers, &mut effects) {
            effects.extend(self.finish_stop(id, timers));
            return effects;
        }
        self.plugins.remove(id);
        let message = Message::new("plugin-suspended").arg("plugin", id);
        effects.extend([
            plugin_notice(Severity::Warning, id, message),
            Effect::Suspended(id.to_owned()),
        ]);
        effects
    }

    fn rendered(&mut self, id: &str, frame: &Json, permissions: &Permissions) -> Vec<Effect> {
        let mode = self.plugins[id].start.mode;
        // The sequencer numbers the frame when presentation sends it.
        let last = self.live[id].revision;
        let parsed = RenderFrame::parse(Seq::new(0), id, &frame.to_string(), mode)
            .map_err(|error| error.to_string())
            .and_then(|(frame, warnings)| match last {
                // A repeated revision would read as a new run to a host, wiping its controls.
                Some(last) if frame.revision <= last => Err(format!(
                    "revision {} is not above the last, {last}",
                    frame.revision
                )),
                _ => Ok((frame, warnings)),
            });
        match parsed {
            Ok((frame, warnings)) => {
                for warning in warnings {
                    self.logger.log(&Record {
                        level: Level::Warn,
                        plugin: Some(id),
                        message: &warning,
                        fields: &[],
                    });
                }
                let live = self.live.get_mut(id).expect("only a live plugin renders");
                live.revision = Some(frame.revision);
                for (&slot, tree) in &frame.slots {
                    let mut ids = Vec::new();
                    if let Some(tree) = tree {
                        handler_ids(tree, &mut ids);
                    }
                    live.handlers.insert(slot, ids);
                }
                self.load_images(id, &frame, permissions);
                vec![Effect::Rendered(frame)]
            }
            Err(error) => {
                let now = self.clock.monotonic();
                let plugin = self
                    .plugins
                    .get_mut(id)
                    .expect("only a started plugin renders");
                let text = plugin.errors.notice(now, &error);
                text.map_or_else(Vec::new, |text| {
                    vec![notice(
                        Severity::Error,
                        id,
                        Message::new("plugin-frame-refused"),
                        text,
                    )]
                })
            }
        }
    }

    fn serve(
        &mut self,
        id: &str,
        call: PluginCall,
        permissions: &Permissions,
        timers: &dyn Scheduler,
    ) -> Vec<Effect> {
        if let Some(effects) = self.serve_fetch(id, &call, permissions) {
            return effects;
        }
        let live = self.live.get_mut(id).expect("only a live plugin calls");
        let plugin = services::Plugin {
            id,
            declared: &self.plugins[id].start.load.declared,
            storage: live.storage.as_mut(),
        };
        let (call_id, api) = (call.id, call.api);
        let now = self.clock.monotonic();
        let served = if api.name().starts_with("notch.") {
            match permissions.check(id, plugin.declared, api, now) {
                Ok(()) => {
                    let plugin = id.to_owned();
                    return vec![Effect::Notch { plugin, call }];
                }
                Err(error) => refusal(call_id, error),
            }
        } else {
            services::serve(call, plugin, permissions, &mut self.clipboard, now, timers)
                // shortcut: `fetch` on a lifecycle built without `with_network` rejects.
                .unwrap_or_else(|| {
                    let message = format!("`{}` isn't available yet", api.name());
                    refusal(call_id, type_error(message))
                })
        };
        if let Some(reply) = served.reply {
            reply_to(&*live.sandbox, reply);
        }
        served.effect.map(Effect::Port).into_iter().collect()
    }

    fn reply_answer(&self, answer: Answer) {
        self.reply(&answer.plugin, answer.reply);
    }
}

/// Posts what `id`'s sandbox of this `generation` sends, from its thread.
fn poster(post: &Post, id: &str, generation: u32) -> impl Fn(Sent) + Clone + Send + 'static {
    let (post, plugin) = (Arc::clone(post), id.to_owned());
    move |sent| {
        post(PluginEvent {
            plugin: plugin.clone(),
            generation,
            sent,
        });
    }
}

fn answered(post: &Post, id: &str, generation: u32, job: Job) -> Answered {
    let post = poster(post, id, generation);
    Box::new(move |outcome| post(Sent::Answered(job, outcome)))
}

/// What `start`'s plugin declares and was granted, in its manifest's order.
fn usable(start: &Start, permissions: &Permissions) -> Vec<Permission> {
    let granted = permissions.granted(&start.load.plugin);
    let declared = start.load.declared.iter().copied();
    declared.filter(|p| granted.contains(p)).collect()
}

fn handler_ids(node: &Node, ids: &mut Vec<String>) {
    ids.extend(node.handlers.values().map(|h| h.as_str().to_owned()));
    for child in &node.children {
        handler_ids(child, ids);
    }
}

fn reply_to(sandbox: &dyn Sandbox, reply: HostReply) {
    let outcome = match reply.outcome {
        HostOutcome::Ok(value) => Ok(value),
        HostOutcome::Error(error) => Err(error),
    };
    sandbox.reply(reply.id, outcome);
}

fn refusal(id: RequestId, error: HostError) -> Served {
    Served {
        effect: None,
        reply: Some(HostReply {
            id,
            outcome: HostOutcome::Error(error),
        }),
    }
}

fn type_error(message: String) -> HostError {
    HostError {
        name: HostErrorName::TypeError,
        message,
    }
}

/// At most one error notice per plugin in this window; the rest are counted into the next.
const NOTICE_INTERVAL: Duration = Duration::from_secs(1);

/// A plugin's error notices (failed jobs and refused frames), kept few and short: a plugin
/// throwing 20 MB 20 times a second mustn't flood the host.
// shortcut: the held count misses throws the inbox dropped past its queue cap, and is reported
// only with the plugin's next error, never once a burst ends; upgrade (count drops in the inbox,
// a flush timer here) if users read the count as exact.
#[derive(Default)]
struct Errors {
    last: Option<Duration>,
    held: usize,
}

impl Errors {
    /// The text to tell the user of an error at `now`, cut as the sandbox's console cuts lines;
    /// `None` while the last notice is under [`NOTICE_INTERVAL`] old.
    fn notice(&mut self, now: Duration, error: &str) -> Option<Message> {
        if self
            .last
            .is_some_and(|last| now.saturating_sub(last) < NOTICE_INTERVAL)
        {
            self.held += 1;
            return None;
        }
        self.last = Some(now);
        let text = Message::new("text").arg("text", cut(error).into_owned());
        let held = std::mem::take(&mut self.held) as u64;
        Some(if held > 0 {
            Message::new("plugin-errors-held")
                .arg("error", text)
                .arg("count", held)
        } else {
            text
        })
    }
}

/// The notice `message` about `plugin`, whose error is `error`.
fn notice(severity: Severity, plugin: &str, message: Message, error: Message) -> Effect {
    let message = message.arg("plugin", plugin).arg("error", error);
    plugin_notice(severity, plugin, message)
}

fn plugin_notice(severity: Severity, plugin: &str, message: Message) -> Effect {
    Effect::Port(HostCall::Notify(HostNotice {
        severity,
        plugin: Some(plugin.to_owned()),
        message: l10n::render(&message),
    }))
}
