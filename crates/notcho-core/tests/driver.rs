//! The driver (spec §5.1, §8, §9): state machines, stage and plugin manager in one step per input.
//! Plugins run on the fake engine; what they send is fed in as their sandboxes would post it.

use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use notcho_core::actor::{Input, Logic};
use notcho_core::clock::VirtualClock;
use notcho_core::driver::Driver;
use notcho_core::host::{HostCall, RecordingHost};
use notcho_core::installer::{Code, Installer, MemoryPluginFiles, PROMPT_TIMEOUT, PluginFiles};
use notcho_core::kv::{Entries, KvStore, MemoryKvStore};
use notcho_core::lifecycle::{Lifecycle, PluginEvent, Sent};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::manager::{HostContext, Manager, SideLoadError};
use notcho_core::package::{Package, PackageError};
use notcho_core::permissions::Permissions;
use notcho_core::presentation::Sequence;
use notcho_core::registry::Registry;
use notcho_core::sandbox::{FakeEngine, FakeJob, JobError, Outbound};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::services::settings::{Setting, SettingsService};
use notcho_core::settings::{MemorySettingsRepo, SettingsRepo};
use notcho_core::state::DisplayChoice;
use notcho_protocol::bridge::{ColorScheme, Environment, HostApi, Platform, Preferences};
use notcho_protocol::event::{
    Appearance, HostEvent, Key, KeyEvent, Modifiers, PointerEvent, PointerKind, RequestId,
    SystemEvent,
};
use notcho_protocol::frame::{Animation, Spring, StateFrame, VisiblePlugins};
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect};
use notcho_protocol::permission::{Permission, PermissionDecision, PermissionRequest};
use notcho_protocol::state::{NotchState, OpenedBy, PublicState};
use notcho_protocol::wire::{Arbitration, CompactOwnership, PluginArbitration};
use serde_json::{Value as Json, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const A: &str = "com.example.a";
const B: &str = "com.example.b";
const HOVER: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_secs(1);

fn manifest(id: &str, category: &str, presentation: &str, permissions: &[&str]) -> Json {
    json!({
        "schemaVersion": 1, "id": id, "name": "Test", "version": "1.0.0",
        "category": category, "presentation": presentation,
        "engines": { "notcho": "^1.0.0" }, "permissions": permissions,
        "build": { "sdk": "1.0.0", "abi": 1 }
    })
}

fn package(manifest: &Json) -> Package {
    Package {
        manifest: manifest.to_string(),
        code: "export default {}".to_owned(),
        source_map: None,
        assets: BTreeMap::new(),
    }
}

fn laptop() -> DisplayInfo {
    let bounds = Rect::new(0.0, 0.0, 1512.0, 982.0).unwrap();
    let notch = Rect::new(653.0, 0.0, 206.0, 32.0).unwrap();
    DisplayInfo::new(id(), bounds, 2.0, Some(notch), 37.0, true).unwrap()
}

fn id() -> DisplayId {
    DisplayId::new("laptop").unwrap()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

type Posted = Arc<Mutex<Vec<PluginEvent>>>;

struct Rig {
    driver: Driver,
    engine: FakeEngine,
    posted: Posted,
    clock: Arc<VirtualClock>,
    timers: Arc<ClockScheduler>,
    logger: Arc<CapturingLogger>,
    host: Arc<RecordingHost>,
    /// What the driver asked of hosts at its first input, which carries its start's calls.
    calls: Vec<HostCall>,
    /// The last frame revision `render` sent; each frame's must be above it.
    revision: u64,
}

/// `(manifest, enabled, granted)` for each installed plugin.
type Installed<'a> = &'a [(Json, bool, &'a [&'a str])];

fn rig(installed: Installed, legacy: &[&str]) -> Rig {
    rig_on(installed, legacy, MemoryPluginFiles::default(), [])
}

fn rig_on(
    installed: Installed,
    legacy: &[&str],
    files: MemoryPluginFiles,
    outcomes: impl IntoIterator<Item = Result<Json, JobError>>,
) -> Rig {
    rig_with(
        installed,
        json!({ "enabledPlugins": legacy }),
        files,
        outcomes,
    )
}

fn rig_with(
    installed: Installed,
    settings: Json,
    files: MemoryPluginFiles,
    outcomes: impl IntoIterator<Item = Result<Json, JobError>>,
) -> Rig {
    rig_numbering(installed, settings, files, outcomes, Sequence::default())
}

/// A rig whose driver numbers frames on `frames`, as one rebuilt after a core crash does.
fn rig_numbering(
    installed: Installed,
    settings: Json,
    files: MemoryPluginFiles,
    outcomes: impl IntoIterator<Item = Result<Json, JobError>>,
    frames: Sequence,
) -> Rig {
    let mut rig = bare(installed, settings, files, outcomes, frames);
    let displayed = rig.send(HostEvent::DisplaysChanged(vec![laptop()]));
    rig.calls.extend(displayed);
    rig
}

/// A rig whose host hasn't listed its displays yet.
fn bare(
    installed: Installed,
    settings: Json,
    files: MemoryPluginFiles,
    outcomes: impl IntoIterator<Item = Result<Json, JobError>>,
    frames: Sequence,
) -> Rig {
    let files = Arc::new(files);
    let mut stored = Entries::new();
    for (manifest, enabled, granted) in installed {
        let id = manifest["id"].as_str().unwrap();
        files.replace(id, &package(manifest)).unwrap();
        stored.insert(
            id.to_owned(),
            json!({ "enabled": enabled, "granted": granted }),
        );
    }
    let store = Arc::new(MemoryKvStore::default());
    store.flush(&stored).unwrap();
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let timers = Arc::new(ClockScheduler::new(clock.clone()));
    let logger = Arc::new(CapturingLogger::new(Level::Debug));
    let host = Arc::new(RecordingHost::new());
    let engine = FakeEngine::new(outcomes);
    let posted = Posted::default();
    let mut permissions = Permissions::default();
    let registry = Registry::load(store, &*files, &*logger, &mut permissions).unwrap();
    let post = {
        let posted = posted.clone();
        Arc::new(move |event| lock(&posted).push(event))
    };
    let lifecycle = Lifecycle::new(
        Arc::new(engine.clone()),
        post,
        clock.clone(),
        logger.clone(),
    );
    let context = HostContext {
        platform: Platform::Macos,
        environment: Environment::Test,
        preferences: Preferences::default(),
        features: Vec::new(),
        state: PublicState::Compact,
        display: laptop(),
    };
    let installer = Installer::new("1.0.0", host.clone(), files.clone());
    let manager = Manager::new(
        files,
        registry,
        installer,
        lifecycle,
        context,
        logger.clone(),
    );
    let repo = Arc::new(MemorySettingsRepo::default());
    let Json::Object(settings) = settings else {
        panic!("settings are an object")
    };
    repo.save(&settings).unwrap();
    let settings = SettingsService::load(repo, host.clone());
    let driver = Driver::new(
        manager,
        permissions,
        settings,
        clock.clone(),
        logger.clone(),
        &*timers,
        frames,
    );
    let mut rig = Rig {
        driver,
        engine,
        posted,
        clock,
        timers,
        logger,
        host,
        calls: Vec::new(),
        revision: 0,
    };
    rig.calls = rig.pump();
    rig
}

impl Rig {
    fn input(&mut self, input: Input) -> Vec<HostCall> {
        let mut calls = self.driver.handle(input, &*self.timers);
        calls.extend(self.pump());
        calls
    }

    /// Hands what sandboxes posted to the driver, as the actor would.
    fn pump(&mut self) -> Vec<HostCall> {
        let mut calls = Vec::new();
        loop {
            let events: Vec<_> = lock(&self.posted).drain(..).collect();
            if events.is_empty() {
                return calls;
            }
            for event in events {
                calls.extend(self.driver.handle(Input::Plugin(event), &*self.timers));
            }
        }
    }

    fn send(&mut self, event: HostEvent) -> Vec<HostCall> {
        self.input(Input::Host(event))
    }

    /// Moves the clock on and fires what fell due, as the actor would.
    fn advance(&mut self, by: Duration) -> Vec<HostCall> {
        self.clock.advance(by);
        let mut due = Vec::new();
        self.timers.fire_due(&mut |id| due.push(id));
        due.into_iter()
            .flat_map(|id| self.input(Input::Timer(id)))
            .collect()
    }

    /// What `plugin`'s sandbox of `generation` sends unasked.
    fn from(&mut self, plugin: &str, generation: u32, message: Outbound) -> Vec<HostCall> {
        let sent = Sent::Outbound(message);
        let plugin = plugin.to_owned();
        self.input(Input::Plugin(PluginEvent {
            plugin,
            generation,
            sent,
        }))
    }

    fn call(&mut self, plugin: &str, generation: u32, api: HostApi, args: Json) -> Vec<HostCall> {
        let call = Outbound::Call {
            id: RequestId(7),
            api,
            args,
        };
        self.from(plugin, generation, call)
    }

    fn render(&mut self, plugin: &str, generation: u32, slots: Json) -> Vec<HostCall> {
        self.revision += 1;
        let frame = json!({ "revision": self.revision, "slots": slots });
        let mut calls = self.from(plugin, generation, Outbound::render(frame));
        calls.extend(self.advance(Duration::ZERO));
        calls
    }

    fn pointer(&mut self, kind: PointerKind) -> Vec<HostCall> {
        let display = id();
        self.send(HostEvent::Pointer(PointerEvent { display, kind }))
    }

    fn key(&mut self, key: Key) -> Vec<HostCall> {
        let modifiers = Modifiers::default();
        self.send(HostEvent::Key(KeyEvent { key, modifiers }))
    }

    /// Hovers the notch open and lets it settle.
    fn expand(&mut self) -> Vec<HostCall> {
        let mut calls = self.pointer(PointerKind::Enter);
        calls.extend(self.advance(HOVER));
        calls.extend(self.advance(SETTLE));
        calls
    }

    /// The hooks called on plugins since `from` jobs, as (method, args).
    fn hooks_since(&self, from: usize) -> Vec<(String, Vec<Json>)> {
        self.engine.jobs()[from..]
            .iter()
            .filter_map(|job| match job {
                FakeJob::Call(method, args) if method != "onLoad" => {
                    Some((method.clone(), args.clone()))
                }
                _ => None,
            })
            .collect()
    }

    fn jobs(&self) -> usize {
        self.engine.jobs().len()
    }

    fn page(&self) -> Option<String> {
        let registry = self.driver.stage().registry();
        registry.opening_page().map(str::to_owned)
    }
}

fn states(calls: &[HostCall]) -> Vec<StateFrame> {
    calls
        .iter()
        .filter_map(|call| match call {
            HostCall::ApplyState(frame) => Some(frame.clone()),
            _ => None,
        })
        .collect()
}

fn renders(calls: &[HostCall]) -> usize {
    calls
        .iter()
        .filter(|call| matches!(call, HostCall::Render(_)))
        .count()
}

fn hook(method: &str, args: Vec<Json>) -> (String, Vec<Json>) {
    (method.to_owned(), args)
}

fn widget(id: &str) -> Json {
    manifest(id, "widget", "on-demand", &[])
}

const BOTH: fn() -> Json = || {
    json!({
        "compactLeading": { "type": "Text", "props": { "value": "c" } },
        "expanded": { "type": "Text", "props": { "value": "e" } },
    })
};

/// A rig with A (generation 1) and B (generation 2) loaded, A active with a page, B with a page.
fn two_pages() -> Rig {
    let mut rig = rig(&[(widget(A), true, &[]), (widget(B), true, &[])], &[]);
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, BOTH());
    rig.render(B, 2, json!({ "expanded": null }));
    rig
}

const OPEN: NotchState = NotchState::Expanded {
    opened_by: OpenedBy::User,
    focused: false,
};

// ---- Startup -----------------------------------------------------------------------------------

#[test]
fn startup_enables_the_plugins_settings_stored_then_launches_every_enabled_one() {
    let rig = rig(
        &[(widget(A), false, &[]), (widget(B), true, &[])],
        &[A, "com.example.gone"],
    );
    let loads = rig.engine.jobs();
    let loaded: Vec<&str> = loads
        .iter()
        .filter_map(|job| match job {
            FakeJob::Load(load) => Some(load.plugin.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(loaded, [A, B]);
    assert!(rig.driver.manager().registry().get(A).unwrap().enabled);
    let logged = rig.logger.records();
    assert!(
        logged
            .iter()
            .any(|r| r.message.contains("not enabled from settings")),
        "{logged:?}"
    );
}

#[test]
fn a_plugin_that_cant_start_is_reported_at_the_first_input() {
    let rig = rig_on(
        &[(widget(A), true, &[])],
        &[],
        MemoryPluginFiles::default(),
        [Err(JobError::Threw("SyntaxError".to_owned()))],
    );
    let notified = rig
        .calls
        .iter()
        .any(|c| matches!(c, HostCall::Notify(n) if n.message.contains("SyntaxError")));
    assert!(notified, "{:?}", rig.calls);
}

#[test]
fn the_user_s_priority_order_picks_the_compact_owner() {
    let mut rig = rig_with(
        &[(widget(A), true, &[]), (widget(B), true, &[])],
        json!({ "priorityOrder": [B, A] }),
        MemoryPluginFiles::default(),
        [],
    );
    // A, activated last, would win the tie without the user's order.
    rig.call(B, 2, HostApi::NotchSetActive, json!(true));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    let registry = rig.driver.stage().registry();
    assert_eq!(
        registry.compact_owner(),
        Some(B),
        "first in the user's order"
    );
}

#[test]
fn the_installed_plugins_are_listed_in_the_user_s_priority_order() {
    let rig = rig_with(
        &[(widget(A), true, &[]), (widget(B), false, &[])],
        json!({ "priorityOrder": [B, A] }),
        MemoryPluginFiles::default(),
        [],
    );
    let listed: Vec<(String, bool)> = rig
        .driver
        .plugins()
        .into_iter()
        .map(|plugin| (plugin.id, plugin.enabled))
        .collect();
    assert_eq!(listed, [(B.to_owned(), false), (A.to_owned(), true)]);
}

// ---- Settings changed at run time (T-807i) -----------------------------------------------------

#[test]
fn a_new_priority_order_picks_the_compact_owner_at_once() {
    let mut rig = rig(&[(widget(A), true, &[]), (widget(B), true, &[])], &[]);
    rig.call(B, 2, HostApi::NotchSetActive, json!(true));
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    assert_eq!(rig.driver.stage().registry().compact_owner(), Some(A));
    let timers = Arc::clone(&rig.timers);
    let from = rig.jobs();
    let order = Setting::PriorityOrder(vec![B.to_owned(), A.to_owned()]);
    let calls = rig.driver.set(order, &*timers).unwrap();
    assert_eq!(rig.driver.stage().registry().compact_owner(), Some(B));
    let slots = |method: &str| {
        let slot = |name: &str| hook(method, vec![json!(name)]);
        [slot("compactLeading"), slot("compactTrailing")]
    };
    let [unmounts, mounts] = [slots("unmount"), slots("mount")];
    assert_eq!(
        rig.hooks_since(from),
        [unmounts, mounts].concat(),
        "A's slots, then B's"
    );
    let [frame] = states(&calls).try_into().unwrap();
    assert_eq!(
        frame.frame.width(),
        206.0 + 160.0,
        "both are medium: the notch keeps its shape"
    );
    assert_eq!(frame.visible.compact.as_deref(), Some(B), "B's slots show");
}

#[test]
fn a_new_compact_width_redraws_the_notch_and_an_unchanged_or_invalid_one_does_nothing() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    let timers = Arc::clone(&rig.timers);
    let calls = rig
        .driver
        .set(Setting::CompactWidth(50.0), &*timers)
        .unwrap();
    let [frame] = states(&calls).try_into().unwrap();
    assert_eq!(
        frame.frame.width(),
        206.0 + 100.0,
        "capped at the user's width"
    );
    assert_eq!(rig.driver.settings().compact_width, 50.0);
    let same = rig.driver.set(Setting::CompactWidth(50.0), &*timers);
    assert_eq!(same, Ok(Vec::new()));
    assert!(
        rig.driver
            .set(Setting::CompactWidth(1.0), &*timers)
            .is_err()
    );
}

#[test]
fn a_new_display_choice_lays_the_notches_out_again() {
    let mut rig = rig(&[], &[]);
    let bounds = Rect::new(1512.0, 0.0, 1920.0, 1080.0).unwrap();
    let screen = DisplayId::new("screen").unwrap();
    let external = DisplayInfo::new(screen.clone(), bounds, 1.0, None, 25.0, false).unwrap();
    rig.send(HostEvent::DisplaysChanged(vec![laptop(), external]));
    let timers = Arc::clone(&rig.timers);
    let calls = rig
        .driver
        .set(Setting::Display(DisplayChoice::All), &*timers)
        .unwrap();
    let drawn: Vec<DisplayId> = states(&calls).into_iter().map(|f| f.display).collect();
    assert_eq!(drawn, [screen], "a notch on the external display too");
}

// ---- Displays and state frames -----------------------------------------------------------------

fn screen() -> DisplayInfo {
    let bounds = Rect::new(1512.0, 0.0, 1920.0, 1080.0).unwrap();
    let screen = DisplayId::new("screen").unwrap();
    DisplayInfo::new(screen, bounds, 1.0, None, 25.0, false).unwrap()
}

#[test]
fn a_display_that_loses_the_notch_is_told_with_a_hidden_frame_first() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    let owned = rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    let [last] = states(&owned).try_into().unwrap();
    // The lid closes: the built-in display goes and the notch moves to the external one.
    let closed = rig.send(HostEvent::DisplaysChanged(vec![screen()]));
    let [left, moved] = states(&closed).try_into().unwrap();
    assert_eq!(left.display, id());
    assert_eq!(left.state, NotchState::Hidden);
    assert_eq!(left.animation, Animation::None);
    assert_eq!(left.visible, VisiblePlugins::default(), "shows nothing");
    assert_eq!(
        (left.frame, &left.appearance),
        (last.frame, &last.appearance)
    );
    assert!(left.seq.is_newer_than(last.seq));
    assert_eq!(moved.display, *screen().id());
    assert!(moved.seq.is_newer_than(left.seq));
}

#[test]
fn a_display_that_regains_the_notch_is_drawn_again() {
    let mut rig = rig(&[], &[]);
    rig.send(HostEvent::DisplaysChanged(vec![screen()]));
    let opened = rig.send(HostEvent::DisplaysChanged(vec![laptop(), screen()]));
    let drawn: Vec<(DisplayId, NotchState)> = states(&opened)
        .into_iter()
        .map(|f| (f.display, f.state))
        .collect();
    assert_eq!(
        drawn,
        [
            (screen().id().clone(), NotchState::Hidden),
            (id(), NotchState::Idle)
        ],
        "the lid opens: the notch is back on the laptop"
    );
}

#[test]
fn the_first_displays_draw_an_idle_notch_and_tell_plugins_their_display() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    let [frame] = states(&rig.calls).try_into().unwrap();
    assert_eq!(frame.state, NotchState::Idle);
    assert_eq!(frame.animation, Animation::None);
    assert_eq!(
        frame.frame,
        Rect::new(653.0, 0.0, 206.0, 32.0).unwrap(),
        "no owner"
    );
    assert_eq!(frame.display, id());
    let jobs = rig.engine.jobs();
    let told = jobs.iter().any(|j| {
        matches!(j, FakeJob::Call(m, args) if m == "onDisplayChange" && args[0]["id"] == "laptop")
    });
    assert!(told, "{jobs:?}");

    let from = rig.jobs();
    let again = rig.send(HostEvent::DisplaysChanged(vec![laptop()]));
    assert!(states(&again).is_empty(), "nothing changed: {again:?}");
    assert!(rig.hooks_since(from).is_empty());
}

#[test]
fn with_no_display_nothing_is_drawn_or_told() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    let calls = rig.send(HostEvent::DisplaysChanged(Vec::new()));
    let [left] = states(&calls).try_into().unwrap();
    assert_eq!((left.display, left.state), (id(), NotchState::Hidden));
    let from = rig.jobs();
    let calls = rig.pointer(PointerKind::Enter);
    assert!(calls.is_empty());
    assert!(rig.hooks_since(from).is_empty());
}

#[test]
fn an_owner_widens_the_notch_with_a_spring_and_mounts_its_compact_slots() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    let from = rig.jobs();
    let calls = rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    let [frame] = states(&calls).try_into().unwrap();
    assert_eq!(frame.frame.width(), 206.0 + 160.0, "two medium slots");
    assert!(matches!(frame.animation, Animation::Spring(_)));
    assert_eq!(
        rig.hooks_since(from),
        [
            hook("mount", vec![json!("compactLeading")]),
            hook("mount", vec![json!("compactTrailing")]),
        ]
    );
    let calls = rig.render(A, 1, BOTH());
    assert_eq!(renders(&calls), 1, "its compact slot is visible");
}

// ---- Expanding and pages -----------------------------------------------------------------------

#[test]
fn hovering_opens_the_owner_s_page_and_tells_plugins() {
    let mut rig = two_pages();
    let from = rig.jobs();
    let peek = rig.pointer(PointerKind::Enter);
    assert_eq!(states(&peek)[0].state, NotchState::Peek);
    let opening = rig.advance(HOVER);
    let frame = &states(&opening)[0];
    assert!(matches!(frame.state, NotchState::Expanding { .. }));
    assert_eq!(frame.frame.size(), notcho_core::geometry::panel_size(None));
    let settled = rig.advance(SETTLE);
    assert_eq!(states(&settled)[0].state, OPEN);
    assert_eq!(states(&settled)[0].animation, Animation::None);
    assert_eq!(rig.page().as_deref(), Some(A));
    let hooks = rig.hooks_since(from);
    for expected in [
        hook("onStateChange", vec![json!("peek")]),
        hook("unmount", vec![json!("compactLeading")]),
        hook("mount", vec![json!("expanded")]),
        hook("onExpand", vec![]),
        hook("onStateChange", vec![json!("expanded")]),
    ] {
        assert!(hooks.contains(&expected), "{expected:?} in {hooks:?}");
    }
}

/// What `two_pages`' notch shows: with a page, the page list A, B for the dots.
fn shows(compact: Option<&str>, page: Option<&str>) -> VisiblePlugins {
    let pages = if page.is_some() { vec![A, B] } else { vec![] };
    VisiblePlugins {
        compact: compact.map(str::to_owned),
        page: page.map(str::to_owned),
        pages: pages.into_iter().map(str::to_owned).collect(),
    }
}

fn select(rig: &mut Rig, plugin: &str) -> Vec<HostCall> {
    let plugin = plugin.to_owned();
    rig.send(HostEvent::SelectPage { plugin })
}

#[test]
fn a_clicked_page_dot_shows_its_page() {
    let mut rig = two_pages();
    rig.expand();
    let from = rig.jobs();
    let calls = select(&mut rig, B);
    let [frame] = states(&calls).try_into().unwrap();
    assert_eq!(frame.state, OPEN);
    assert_eq!(frame.visible, shows(None, Some(B)));
    assert_eq!(
        rig.hooks_since(from),
        [
            hook("onCollapse", vec![]),
            hook("unmount", vec![json!("expanded")]),
            hook("mount", vec![json!("expanded")]),
            hook("onExpand", vec![]),
        ]
    );
}

#[test]
fn the_visible_page_s_dot_changes_nothing() {
    let mut rig = two_pages();
    rig.expand();
    let from = rig.jobs();
    let calls = select(&mut rig, A);
    assert!(states(&calls).is_empty(), "{calls:?}");
    assert!(rig.hooks_since(from).is_empty());
}

#[test]
fn a_dot_for_a_page_that_went_changes_nothing() {
    let mut rig = two_pages();
    rig.expand();
    rig.from(B, 2, Outbound::Failed(JobError::OutOfMemory));
    let from = rig.jobs();
    for gone in [B, "com.example.unknown"] {
        let calls = select(&mut rig, gone);
        assert!(states(&calls).is_empty(), "{gone}: {calls:?}");
    }
    assert!(rig.hooks_since(from).is_empty());
}

#[test]
fn a_dot_while_the_panel_rests_changes_nothing() {
    let mut rig = two_pages();
    let calls = select(&mut rig, B);
    assert!(states(&calls).is_empty(), "{calls:?}");
    rig.expand();
    assert_eq!(
        states(&rig.key(Key::Left)).len(),
        0,
        "the panel still opened on the owner's page, the first"
    );
}

#[test]
fn a_single_page_is_listed_alone() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, BOTH());
    let calls = rig.expand();
    let open = states(&calls).last().unwrap().visible.clone();
    assert_eq!(open.pages, [A], "one page: the host draws no dots");
}

#[test]
fn the_page_list_follows_pages_that_go() {
    let mut rig = two_pages();
    rig.expand();
    let calls = rig.from(B, 2, Outbound::Failed(JobError::OutOfMemory));
    let [frame] = states(&calls).try_into().unwrap();
    assert_eq!(frame.visible.page.as_deref(), Some(A));
    assert_eq!(frame.visible.pages, [A], "B's dot goes");
}

#[test]
fn state_frames_say_whose_trees_the_notch_shows() {
    let mut rig = two_pages();
    let owner = states(&rig.calls).last().unwrap().visible.clone();
    assert_eq!(owner, shows(None, None), "no owner at the first frame");
    let calls = rig.call(B, 2, HostApi::NotchSetActive, json!(false));
    assert!(states(&calls).is_empty(), "nothing changed");
    let calls = rig.call(A, 1, HostApi::NotchSetActive, json!(false));
    let [frame] = states(&calls).try_into().unwrap();
    assert_eq!(frame.visible, shows(None, None), "the owner went");
    let calls = rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    assert_eq!(states(&calls)[0].visible, shows(Some(A), None));

    let peek = rig.pointer(PointerKind::Enter);
    assert_eq!(states(&peek)[0].visible, shows(Some(A), None));
    let opening = rig.advance(HOVER);
    assert_eq!(states(&opening)[0].visible, shows(None, Some(A)));
    rig.advance(SETTLE);
    let turned = rig.key(Key::Right);
    let [frame] = states(&turned).try_into().unwrap();
    assert_eq!(frame.state, OPEN, "the same state and shape");
    assert_eq!(frame.visible, shows(None, Some(B)), "only the page changed");
    let mut calls = rig.pointer(PointerKind::Exit);
    calls.extend(rig.advance(SETTLE));
    calls.extend(rig.advance(SETTLE));
    let seen: Vec<_> = states(&calls)
        .into_iter()
        .map(|f| (f.state, f.visible))
        .collect();
    assert_eq!(
        seen,
        [
            (NotchState::Collapsing, shows(None, Some(B))),
            (NotchState::Idle, shows(Some(A), None)),
        ],
        "the page animates out, then the owner's compact slots show"
    );
}

#[test]
fn without_pages_hovering_stays_at_peek() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    rig.render(A, 1, json!({ "compactLeading": null }));
    rig.pointer(PointerKind::Enter);
    let calls = rig.advance(HOVER);
    assert!(states(&calls).is_empty(), "{calls:?}");
}

#[test]
fn arrow_keys_turn_the_page_within_the_pages() {
    let mut rig = two_pages();
    rig.expand();
    let from = rig.jobs();
    rig.key(Key::Left);
    assert!(rig.hooks_since(from).is_empty(), "A is the first page");
    rig.key(Key::Right);
    assert_eq!(
        rig.hooks_since(from),
        [
            hook("onCollapse", vec![]),
            hook("unmount", vec![json!("expanded")]),
            hook("mount", vec![json!("expanded")]),
            hook("onExpand", vec![]),
        ]
    );
    let from = rig.jobs();
    rig.key(Key::Right);
    rig.key(Key::Return);
    assert!(rig.hooks_since(from).is_empty(), "B is the last page");
    rig.key(Key::Left);
    assert_eq!(rig.hooks_since(from).len(), 4, "back to A");
}

#[test]
fn a_page_s_size_resizes_the_panel_with_a_spring() {
    let mut rig = two_pages();
    rig.expand();
    let calls = rig.call(A, 1, HostApi::NotchSetExpandedSize, json!("large"));
    let [frame] = states(&calls).try_into().unwrap();
    assert_eq!((frame.frame.width(), frame.frame.height()), (640.0, 360.0));
    assert!(matches!(frame.animation, Animation::Spring(_)));
}

#[test]
fn the_owner_s_spring_moves_the_notch() {
    let mut rig = two_pages();
    let spring = json!({ "response": 0.2, "dampingFraction": 0.6 });
    rig.call(
        A,
        1,
        HostApi::NotchSetAppearance,
        json!({ "spring": spring }),
    );
    let calls = rig.pointer(PointerKind::Enter);
    assert_eq!(
        states(&calls)[0].animation,
        Animation::Spring(Spring::new(0.2, 0.6))
    );
}

#[test]
fn the_visible_plugin_may_collapse_the_panel_and_others_may_not() {
    let mut rig = two_pages();
    rig.expand();
    let calls = rig.call(B, 2, HostApi::NotchCollapse, Json::Null);
    assert!(states(&calls).is_empty(), "B's page isn't visible");
    let calls = rig.call(A, 1, HostApi::NotchCollapse, Json::Null);
    assert_eq!(states(&calls)[0].state, NotchState::Collapsing);
    let from = rig.jobs();
    let calls = rig.advance(SETTLE);
    assert_eq!(states(&calls)[0].state, NotchState::Idle);
    let hooks = rig.hooks_since(from);
    assert_eq!(hooks[0], hook("onCollapse", vec![]), "{hooks:?}");
}

#[test]
fn the_hotkey_focus_and_escape_reach_the_machine() {
    let mut rig = two_pages();
    let calls = rig.send(HostEvent::Hotkey { display: id() });
    assert!(matches!(
        states(&calls)[0].state,
        NotchState::Expanding { focused: true, .. }
    ));
    rig.advance(SETTLE);
    let calls = rig.key(Key::Escape);
    assert_eq!(states(&calls)[0].state, NotchState::Collapsing);
    rig.advance(SETTLE);
    rig.pointer(PointerKind::Enter);
    rig.advance(HOVER);
    let calls = rig.send(HostEvent::Focus(true));
    assert!(matches!(
        states(&calls)[0].state,
        NotchState::Expanding { focused: true, .. }
    ));
}

// ---- Plugins going -----------------------------------------------------------------------------

#[test]
fn when_the_visible_page_s_plugin_stops_the_panel_moves_to_the_next_page() {
    let mut rig = two_pages();
    rig.expand();
    let from = rig.jobs();
    // A's sandbox runs out of memory: a crash, so it goes.
    let calls = rig.from(A, 1, Outbound::Failed(JobError::OutOfMemory));
    let [frame] = states(&calls).try_into().unwrap();
    assert_eq!(frame.state, OPEN, "a user panel stays open");
    assert_eq!(frame.visible.page.as_deref(), Some(B), "on the next page");
    assert!(
        rig.hooks_since(from).contains(&hook("onExpand", vec![])),
        "B's page shows: {:?}",
        rig.hooks_since(from)
    );
    let from = rig.jobs();
    rig.key(Key::Left);
    assert!(rig.hooks_since(from).is_empty(), "B is the only page left");

    // B goes too: no page is left, so the panel collapses.
    let calls = rig.from(B, 2, Outbound::Failed(JobError::OutOfMemory));
    assert_eq!(states(&calls).last().unwrap().state, NotchState::Collapsing);
}

#[test]
fn a_crashed_plugin_comes_back_on_the_stage_after_its_backoff() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    rig.from(A, 1, Outbound::Failed(JobError::OutOfMemory));
    assert!(rig.driver.stage().registry().plugin(A).is_none());
    rig.advance(Duration::from_secs(1));
    assert!(
        rig.driver.stage().registry().plugin(A).is_some(),
        "re-added"
    );
}

#[test]
fn a_page_that_goes_while_the_panel_rests_changes_nothing_shown() {
    let mut rig = two_pages();
    let calls = rig.from(B, 2, Outbound::Failed(JobError::OutOfMemory));
    assert!(states(&calls).is_empty());
}

// ---- Alerts ------------------------------------------------------------------------------------

#[test]
fn a_granted_alert_opens_the_alerting_plugin_s_page_and_collapses_if_it_goes() {
    let alerting = manifest(B, "alert", "on-demand", &["notch.alert"]);
    let mut rig = rig(
        &[(widget(A), true, &[]), (alerting, true, &["notch.alert"])],
        &[],
    );
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, BOTH());
    rig.render(B, 2, json!({ "expanded": null }));
    let from = rig.jobs();
    let calls = rig.call(B, 2, HostApi::NotchExpand, json!({ "duration": 4000 }));
    assert_eq!(
        states(&calls)[0].state,
        NotchState::Expanding {
            opened_by: OpenedBy::Alert,
            focused: false
        }
    );
    let jobs = rig.engine.jobs();
    assert!(jobs.contains(&FakeJob::Reply(RequestId(7), Ok(json!(true)))));
    assert!(rig.hooks_since(from).contains(&hook("onExpand", vec![])));

    let calls = rig.from(B, 2, Outbound::Failed(JobError::OutOfMemory));
    assert_eq!(states(&calls).last().unwrap().state, NotchState::Collapsing);
}

#[test]
fn an_alert_with_no_notch_waits_for_one() {
    let mut rig = rig(&[(alerter(), true, &["notch.alert"])], &[]);
    rig.send(HostEvent::DisplaysChanged(Vec::new()));
    rig.render(B, 1, json!({ "expanded": null }));
    let calls = rig.call(B, 1, HostApi::NotchExpand, json!({}));
    assert!(states(&calls).is_empty(), "{calls:?}");
    assert!(!replied(&rig, true), "granted with no notch");
    let calls = rig.send(HostEvent::DisplaysChanged(vec![laptop()]));
    assert!(replied(&rig, true), "granted once the notch is back");
    assert_eq!(states(&calls)[0].visible.page.as_deref(), Some(B));
}

#[test]
fn an_alert_before_the_first_displays_waits_for_them() {
    let installed: Installed = &[(alerter(), true, &["notch.alert"])];
    let files = MemoryPluginFiles::default();
    let mut rig = bare(installed, json!({}), files, [], Sequence::default());
    rig.render(B, 1, json!({ "expanded": null }));
    rig.call(B, 1, HostApi::NotchExpand, json!({}));
    assert!(!replied(&rig, true), "granted with no notch");
    rig.send(HostEvent::DisplaysChanged(vec![laptop()]));
    assert!(replied(&rig, true), "granted once the notch is there");
}

fn replied(rig: &Rig, granted: bool) -> bool {
    let reply = FakeJob::Reply(RequestId(7), Ok(json!(granted)));
    rig.engine.jobs().contains(&reply)
}

#[test]
fn a_set_active_flood_arms_one_flush_timer() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    for i in 0..1000 {
        rig.call(A, 1, HostApi::NotchSetActive, json!(i % 2 == 0));
    }
    rig.clock.advance(Duration::from_secs(2));
    let mut due = 0;
    rig.timers.fire_due(&mut |_| due += 1);
    assert_eq!(due, 1, "{due} flush timers armed");
}

#[test]
fn an_uninstalled_plugin_s_alert_cooldown_is_forgotten() {
    let mut rig = rig(&[(alerter(), true, &["notch.alert"])], &[]);
    rig.render(B, 1, json!({ "expanded": null }));
    rig.call(B, 1, HostApi::NotchExpand, json!({ "duration": 1000 }));
    assert!(replied(&rig, true));
    let timers = Arc::clone(&rig.timers);
    rig.driver.uninstall(B, &*timers).unwrap();
    rig.pump();
    rig.advance(SETTLE);
    rig.advance(SETTLE);
    rig.advance(SETTLE);
    let code = Code {
        manifest: alerter().to_string(),
        bundle: "export default {}".to_owned(),
        source_map: None,
    };
    rig.driver
        .side_load(code, BTreeMap::new(), &*timers)
        .unwrap();
    rig.pump();
    rig.driver
        .grant(B, vec![Permission::NotchAlert], &*timers)
        .unwrap();
    let from = rig.engine.jobs().len();
    rig.render(B, 2, json!({ "expanded": null }));
    rig.call(B, 2, HostApi::NotchExpand, json!({}));
    let jobs = rig.engine.jobs();
    let again = FakeJob::Reply(RequestId(7), Ok(json!(true)));
    assert!(jobs[from..].contains(&again), "within 30 s: {jobs:?}");
}

#[test]
fn a_plugin_being_uninstalled_keeps_its_alert_cooldown_until_it_is_gone() {
    let mut rig = rig(&[(alerter(), true, &["notch.alert"])], &[]);
    rig.render(B, 1, json!({ "expanded": null }));
    rig.call(B, 1, HostApi::NotchExpand, json!({ "duration": 1000 }));
    assert!(replied(&rig, true));
    rig.advance(SETTLE);
    rig.advance(SETTLE);
    rig.advance(SETTLE);
    let timers = Arc::clone(&rig.timers);
    rig.driver.uninstall(B, &*timers).unwrap();
    // Still unloading, so not yet forgotten: its `onUnload` alerts within 30 s of the last.
    rig.call(B, 1, HostApi::NotchExpand, json!({}));
    assert!(replied(&rig, false), "{:?}", rig.engine.jobs());
}

#[test]
fn an_alert_from_on_unload_is_forgotten_with_the_uninstall_too() {
    let mut rig = rig(&[(alerter(), true, &["notch.alert"])], &[]);
    rig.render(B, 1, json!({ "expanded": null }));
    let timers = Arc::clone(&rig.timers);
    rig.driver.uninstall(B, &*timers).unwrap();
    // Still unloading: its `onUnload` alerts, which starts the cooldown.
    rig.call(B, 1, HostApi::NotchExpand, json!({ "duration": 1000 }));
    assert!(replied(&rig, true));
    rig.pump();
    rig.advance(SETTLE);
    rig.advance(SETTLE);
    rig.advance(SETTLE);
    let code = Code {
        manifest: alerter().to_string(),
        bundle: "export default {}".to_owned(),
        source_map: None,
    };
    rig.driver
        .side_load(code, BTreeMap::new(), &*timers)
        .unwrap();
    rig.pump();
    rig.driver
        .grant(B, vec![Permission::NotchAlert], &*timers)
        .unwrap();
    let from = rig.engine.jobs().len();
    rig.render(B, 2, json!({ "expanded": null }));
    rig.call(B, 2, HostApi::NotchExpand, json!({}));
    let jobs = rig.engine.jobs();
    let again = FakeJob::Reply(RequestId(7), Ok(json!(true)));
    assert!(jobs[from..].contains(&again), "within 30 s: {jobs:?}");
}

#[test]
fn an_alert_of_a_plugin_uninstalled_in_its_crash_backoff_is_forgotten() {
    let mut rig = rig(&[(alerter(), true, &["notch.alert"])], &[]);
    rig.render(B, 1, json!({ "expanded": null }));
    rig.call(B, 1, HostApi::NotchExpand, json!({ "duration": 1000 }));
    assert!(replied(&rig, true));
    rig.from(B, 1, Outbound::Failed(JobError::OutOfMemory));
    let timers = Arc::clone(&rig.timers);
    // Not running, so it is gone at once.
    rig.driver.uninstall(B, &*timers).unwrap();
    rig.pump();
    rig.advance(SETTLE);
    rig.advance(SETTLE);
    rig.advance(SETTLE);
    let code = Code {
        manifest: alerter().to_string(),
        bundle: "export default {}".to_owned(),
        source_map: None,
    };
    rig.driver
        .side_load(code, BTreeMap::new(), &*timers)
        .unwrap();
    rig.pump();
    rig.driver
        .grant(B, vec![Permission::NotchAlert], &*timers)
        .unwrap();
    let from = rig.engine.jobs().len();
    rig.render(B, 2, json!({ "expanded": null }));
    rig.call(B, 2, HostApi::NotchExpand, json!({}));
    let jobs = rig.engine.jobs();
    let again = FakeJob::Reply(RequestId(7), Ok(json!(true)));
    assert!(jobs[from..].contains(&again), "within 30 s: {jobs:?}");
}

#[test]
fn an_alert_without_the_grant_is_refused() {
    let alerting = manifest(B, "alert", "on-demand", &["notch.alert"]);
    let mut rig = rig(&[(alerting, true, &[])], &[]);
    rig.render(B, 1, json!({ "expanded": null }));
    rig.call(B, 1, HostApi::NotchExpand, json!({}));
    let jobs = rig.engine.jobs();
    let refused = jobs
        .iter()
        .any(|j| matches!(j, FakeJob::Reply(_, Err(e)) if e.message.contains("notch.alert")));
    assert!(refused, "{jobs:?}");
}

// ---- Grants changed at run time (T-807j) -------------------------------------------------------

fn alerter() -> Json {
    manifest(B, "alert", "on-demand", &["notch.alert"])
}

impl Rig {
    fn set_grants(&mut self, plugin: &str, granted: &[Permission]) -> Vec<HostCall> {
        let timers = Arc::clone(&self.timers);
        let calls = self.driver.grant(plugin, granted.to_vec(), &*timers);
        let mut calls = calls.unwrap();
        calls.extend(self.pump());
        calls
    }

    fn granted(&self, plugin: &str) -> Vec<Permission> {
        self.driver
            .manager()
            .registry()
            .get(plugin)
            .unwrap()
            .granted
            .clone()
    }
}

#[test]
fn an_alert_granted_after_a_refusal_opens_the_panel() {
    let mut rig = rig(&[(alerter(), true, &[])], &[]);
    rig.render(B, 1, json!({ "expanded": null }));
    rig.call(B, 1, HostApi::NotchExpand, json!({}));
    let calls = rig.set_grants(B, &[Permission::NotchAlert]);
    assert!(states(&calls).is_empty(), "granting shows nothing");
    assert_eq!(rig.granted(B), [Permission::NotchAlert], "stored");
    let calls = rig.call(B, 1, HostApi::NotchExpand, json!({}));
    let alert = NotchState::Expanding {
        opened_by: OpenedBy::Alert,
        focused: false,
    };
    assert_eq!(states(&calls)[0].state, alert);
}

#[test]
fn a_queued_alert_whose_grant_is_revoked_resolves_false_and_never_shows() {
    let mut rig = rig(
        &[(widget(A), true, &[]), (alerter(), true, &["notch.alert"])],
        &[],
    );
    rig.render(A, 1, BOTH());
    rig.render(B, 2, json!({ "expanded": null }));
    rig.expand();
    let calls = rig.call(B, 2, HostApi::NotchExpand, json!({}));
    assert!(states(&calls).is_empty(), "queued while the panel is open");
    let calls = rig.set_grants(B, &[]);
    assert!(states(&calls).is_empty(), "the user's panel stays");
    let jobs = rig.engine.jobs();
    assert!(jobs.contains(&FakeJob::Reply(RequestId(7), Ok(json!(false)))));
    rig.key(Key::Escape);
    let mut calls = rig.pointer(PointerKind::Exit);
    calls.extend(rig.advance(SETTLE));
    calls.extend(rig.advance(SETTLE));
    let opened_by_alert = states(&calls).iter().any(|f| {
        matches!(
            f.state,
            NotchState::Expanding {
                opened_by: OpenedBy::Alert,
                ..
            }
        )
    });
    assert!(!opened_by_alert, "{calls:?}");
}

#[test]
fn revoking_while_an_alert_shows_lets_it_finish() {
    let mut rig = rig(&[(alerter(), true, &["notch.alert"])], &[]);
    rig.render(B, 1, json!({ "expanded": null }));
    let calls = rig.call(B, 1, HostApi::NotchExpand, json!({ "duration": 4000 }));
    assert_eq!(states(&calls)[0].visible.page.as_deref(), Some(B));
    let calls = rig.set_grants(B, &[]);
    assert!(states(&calls).is_empty(), "the alert stays: {calls:?}");
    assert!(rig.granted(B).is_empty());
}

#[test]
fn a_grant_reaches_the_running_plugin() {
    let mut rig = rig(&[(alerter(), true, &["notch.alert"])], &[]);
    rig.set_grants(B, &[]);
    let told = rig.engine.jobs().into_iter().any(
        |j| matches!(j, FakeJob::Call(m, args) if m == "onPermissionsChange" && args == [json!([])]),
    );
    assert!(told, "{:?}", rig.engine.jobs());
}

#[test]
fn grants_of_a_plugin_not_running_are_stored_and_read_when_it_starts() {
    let mut rig = rig(&[(alerter(), false, &[])], &[]);
    let calls = rig.set_grants(B, &[Permission::NotchAlert]);
    assert!(calls.is_empty(), "{calls:?}");
    assert_eq!(rig.granted(B), [Permission::NotchAlert]);
    let timers = Arc::clone(&rig.timers);
    // Grants for an id that isn't installed are kept for a later side-load (spec §13.4).
    let later = rig.driver.grant("com.example.none", Vec::new(), &*timers);
    assert!(later.is_ok());
}

// ---- Routing -----------------------------------------------------------------------------------

#[test]
fn ui_events_clipboard_answers_and_did_wake_reach_the_plugins() {
    let mut rig = two_pages();
    rig.render(
        A,
        1,
        json!({ "expanded": { "type": "Button",
        "props": { "label": "Go" }, "handlers": { "onPress": "1.1" } } }),
    );
    let event = serde_json::from_value(json!({ "revision": 1, "handler": "1.1" })).unwrap();
    rig.send(HostEvent::UiEvent(event));
    assert!(
        rig.engine
            .jobs()
            .iter()
            .any(|j| matches!(j, FakeJob::Call(m, _) if m == "dispatch"))
    );
    rig.send(HostEvent::ClipboardText {
        request_id: RequestId(99),
        text: None,
    });
    let calls = rig.send(HostEvent::System(SystemEvent::DidWake));
    assert!(rig.engine.jobs().contains(&FakeJob::Wake));
    assert!(states(&calls).is_empty(), "an idle notch stays as it is");
    let calls = rig.send(HostEvent::System(SystemEvent::ScreenLocked));
    assert_eq!(states(&calls)[0].state, NotchState::Hidden);
}

#[test]
fn reduce_motion_cross_fades_instead_of_springing() {
    let mut rig = two_pages();
    let appearance = Appearance {
        reduce_motion: true,
        ..appearance()
    };
    assert!(
        rig.send(HostEvent::AppearanceChanged(appearance))
            .is_empty()
    );
    let calls = rig.send(HostEvent::Hotkey { display: id() });
    assert_eq!(states(&calls)[0].animation, Animation::CrossFade);
}

/// The host's appearance with every preference at its default.
fn appearance() -> Appearance {
    Appearance {
        reduce_motion: false,
        increase_contrast: false,
        locale: "en-CA".to_owned(),
        right_to_left: false,
        languages: vec!["en".to_owned()],
        color_scheme: ColorScheme::Light,
    }
}

/// The preferences each `onLoad` carried, in order.
fn loaded_preferences(rig: &Rig) -> Vec<Json> {
    (rig.engine.jobs().into_iter())
        .filter_map(|job| match job {
            FakeJob::Call(method, args) if method == "onLoad" => {
                Some(args[0]["preferences"].clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_change_of_preferences_reaches_every_running_plugin_once() {
    let mut rig = two_pages();
    let from = rig.jobs();
    let dark = Appearance {
        languages: vec!["ar".to_owned(), "en".to_owned()],
        right_to_left: true,
        color_scheme: ColorScheme::Dark,
        ..appearance()
    };
    rig.send(HostEvent::AppearanceChanged(dark.clone()));
    let told = json!({
        "languages": ["ar", "en"],
        "layoutDirection": "rtl",
        "reduceMotion": false,
        "increaseContrast": false,
        "colorScheme": "dark",
    });
    let hooks = rig.hooks_since(from);
    assert_eq!(
        hooks,
        [
            ("onPreferencesChange".to_owned(), vec![told.clone()]),
            ("onPreferencesChange".to_owned(), vec![told])
        ],
        "A and B"
    );

    // The same preferences again, or a change only of the region's formats, tells nobody.
    let from = rig.jobs();
    rig.send(HostEvent::AppearanceChanged(Appearance {
        locale: "ar-EG".to_owned(),
        ..dark
    }));
    assert!(rig.hooks_since(from).is_empty());
}

#[test]
fn a_plugin_started_after_a_change_loads_with_the_new_preferences() {
    let mut rig = rig(&[], &[]);
    assert_eq!(loaded_preferences(&rig), Vec::<Json>::new());
    rig.send(HostEvent::AppearanceChanged(Appearance {
        increase_contrast: true,
        ..appearance()
    }));
    rig.driver
        .load_dev(dev_code("a"), Default::default(), &*rig.timers)
        .unwrap();
    rig.pump();
    assert_eq!(loaded_preferences(&rig)[0]["increaseContrast"], json!(true));
}

#[test]
fn a_timer_nobody_armed_does_nothing() {
    let mut rig = rig(&[], &[]);
    let stray = rig.timers.set_timeout(Duration::ZERO);
    assert!(rig.input(Input::Timer(stray)).is_empty());
}

// ---- Installs ----------------------------------------------------------------------------------

fn zip(manifest: &Json) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("notcho.json", manifest.to_string()),
        ("index.js", "export default {}".to_owned()),
    ] {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn an_install_completes_with_the_user_s_decision_and_starts_the_plugin() {
    let mut rig = rig(&[], &[]);
    let timers = Arc::clone(&rig.timers);
    rig.driver
        .install(&mut Cursor::new(zip(&widget(A))), &*timers)
        .unwrap();
    let asked = rig.host.calls().into_iter().find_map(|c| match c {
        HostCall::Prompt(request) => Some(request.id),
        _ => None,
    });
    let decision = PermissionDecision {
        request_id: asked.unwrap(),
        granted: Vec::<Permission>::new(),
    };
    rig.send(HostEvent::PermissionDecision(decision.clone()));
    assert!(rig.driver.stage().registry().plugin(A).is_some(), "loaded");

    rig.send(HostEvent::PermissionDecision(decision));
    let logged = rig.logger.records();
    assert!(
        logged
            .iter()
            .any(|r| r.message.contains("install not completed")),
        "{logged:?}"
    );
}

#[test]
fn a_declined_install_prompt_installs_nothing() {
    let mut rig = rig(&[], &[]);
    let timers = Arc::clone(&rig.timers);
    rig.driver
        .install(&mut Cursor::new(zip(&widget(A))), &*timers)
        .unwrap();
    let asked = rig.host.calls().into_iter().find_map(|c| match c {
        HostCall::Prompt(request) => Some(request.id),
        _ => None,
    });
    let cancelled = HostEvent::PermissionCancelled {
        request_id: asked.unwrap(),
    };
    rig.send(cancelled.clone());
    assert!(
        rig.driver.stage().registry().plugin(A).is_none(),
        "not loaded"
    );
    assert!(
        rig.logger.records().is_empty(),
        "{:?}",
        rig.logger.records()
    );

    rig.send(cancelled);
    let logged = rig.logger.records();
    assert!(
        logged
            .iter()
            .any(|r| r.message.contains("install not cancelled")),
        "{logged:?}"
    );
}

#[test]
fn an_install_prompt_nobody_answers_is_dismissed_at_its_deadline() {
    let mut rig = rig(&[], &[]);
    let timers = Arc::clone(&rig.timers);
    rig.driver
        .install(&mut Cursor::new(zip(&widget(A))), &*timers)
        .unwrap();
    rig.advance(PROMPT_TIMEOUT);
    let dismissed = rig
        .host
        .calls()
        .into_iter()
        .any(|c| matches!(c, HostCall::Dismiss(_)));
    assert!(dismissed, "the prompt is taken down");
}

#[test]
fn when_the_last_page_s_plugin_stops_the_panel_moves_to_the_one_before() {
    const C: &str = "com.example.c";
    let mut rig = rig(
        &[
            (widget(A), true, &[]),
            (widget(B), true, &[]),
            (widget(C), true, &[]),
        ],
        &[],
    );
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    for (plugin, generation) in [(A, 1), (B, 2), (C, 3)] {
        rig.render(plugin, generation, json!({ "expanded": null }));
    }
    rig.call(B, 2, HostApi::NotchSetExpandedSize, json!("large"));
    rig.expand();
    rig.key(Key::Right);
    rig.key(Key::Right);
    let calls = rig.from(C, 3, Outbound::Failed(JobError::OutOfMemory));
    let [frame] = states(&calls).try_into().unwrap();
    assert_eq!(
        frame.frame.height(),
        360.0,
        "B's large page, not A's opening one"
    );
}

#[test]
fn a_page_that_goes_while_the_panel_collapses_hands_over_to_no_page() {
    let mut rig = two_pages();
    rig.expand();
    rig.call(A, 1, HostApi::NotchCollapse, Json::Null);
    let from = rig.jobs();
    rig.from(A, 1, Outbound::Failed(JobError::OutOfMemory));
    let hooks = rig.hooks_since(from);
    assert!(!hooks.contains(&hook("onExpand", vec![])), "{hooks:?}");
}

#[test]
fn full_screen_leaves_the_notch_when_the_user_says_so() {
    let mut rig = rig_with(
        &[],
        json!({ "hideInFullScreen": false }),
        MemoryPluginFiles::default(),
        [],
    );
    let full = SystemEvent::FullScreenChanged {
        display: id(),
        on: true,
    };
    let calls = rig.send(HostEvent::System(full));
    assert!(states(&calls).is_empty(), "{calls:?}");
}

// ---- Side-loading, grants (T-807f, NOT-248) ----------------------------------------------------

const DEV: &str = "com.example.dev";

fn dev_code(build: &str) -> Code {
    Code {
        manifest: manifest(DEV, "widget", "on-demand", &["notch.alert"]).to_string(),
        bundle: format!("export default {{}}; // {build}"),
        source_map: None,
    }
}

impl Rig {
    fn side_load(&mut self, build: &str) -> Vec<HostCall> {
        let mut calls = self
            .driver
            .side_load(dev_code(build), BTreeMap::new(), &*self.timers)
            .unwrap();
        calls.extend(self.pump());
        calls
    }

    fn may_alert(&self, plugin: &str) -> Option<bool> {
        let registry = self.driver.stage().registry();
        registry.plugin(plugin).map(|p| p.may_alert)
    }
}

#[test]
fn a_side_loaded_plugin_goes_on_the_stage_and_renders() {
    let mut rig = rig(&[], &[]);
    rig.side_load("a");
    assert_eq!(
        rig.may_alert(DEV),
        Some(false),
        "on the stage, nothing granted"
    );
    rig.call(DEV, 1, HostApi::NotchSetActive, json!(true));
    let calls = rig.render(DEV, 1, BOTH());
    assert_eq!(renders(&calls), 1, "{calls:?}");
}

#[test]
fn grants_made_before_a_side_load_reach_the_stage() {
    let mut rig = rig(&[], &[]);
    let calls = rig
        .driver
        .grant(DEV, vec![Permission::NotchAlert], &*rig.timers)
        .unwrap();
    assert_eq!(calls, []);
    rig.side_load("a");
    assert_eq!(rig.may_alert(DEV), Some(true));
}

#[test]
fn the_driver_says_what_a_plugin_is_granted() {
    let mut rig = rig(&[], &[]);
    assert!(rig.driver.granted(DEV).is_empty());
    rig.driver
        .grant(DEV, vec![Permission::NotchAlert], &*rig.timers)
        .unwrap();
    assert_eq!(rig.driver.granted(DEV), [Permission::NotchAlert]);
}

#[test]
fn grants_for_an_installed_plugin_are_stored() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    rig.driver
        .grant(A, vec![Permission::Storage], &*rig.timers)
        .unwrap();
    let registry = rig.driver.manager().registry();
    assert_eq!(registry.get(A).unwrap().granted, [Permission::Storage]);
}

#[test]
fn a_reload_runs_the_new_build_and_an_unload_takes_it_off_the_stage() {
    let mut rig = rig(&[], &[]);
    rig.side_load("a");
    let mut calls = rig.driver.reload(dev_code("b"), &*rig.timers).unwrap();
    calls.extend(rig.pump());
    assert_eq!(calls, [], "nothing shows yet");
    rig.call(DEV, 2, HostApi::NotchSetActive, json!(true));
    assert_eq!(
        renders(&rig.render(DEV, 1, BOTH())),
        0,
        "the old build is gone"
    );
    assert_eq!(renders(&rig.render(DEV, 2, BOTH())), 1);
    rig.driver.unload(DEV, &*rig.timers).unwrap();
    rig.pump();
    assert_eq!(rig.may_alert(DEV), None, "off the stage");
}

#[test]
fn a_restart_reloads_as_a_dev_load_does_and_refuses_what_it_refuses() {
    let mut rig = rig(&[], &[]);
    rig.side_load("a");
    let restarted = rig
        .driver
        .restart_dev(dev_code("b"), BTreeMap::new(), &*rig.timers);
    assert!(restarted.is_ok());
    rig.pump();
    rig.call(DEV, 2, HostApi::NotchSetActive, json!(true));
    assert_eq!(
        renders(&rig.render(DEV, 2, BOTH())),
        1,
        "the new build runs"
    );
    let broken = Code {
        manifest: "not json".into(),
        ..dev_code("c")
    };
    let refused = rig
        .driver
        .restart_dev(broken, BTreeMap::new(), &*rig.timers);
    assert!(refused.is_err());
}

/// Whether `calls` open the panel for an alert.
fn alerted(calls: &[HostCall]) -> bool {
    states(calls).iter().any(|frame| {
        frame.state
            == NotchState::Expanding {
                opened_by: OpenedBy::Alert,
                focused: false,
            }
    })
}

#[test]
fn an_alert_from_on_load_shows_once_the_first_frame_brings_the_page_and_again_after_a_reload() {
    // The SDK runs `onLoad` before it sends its first frame, so the alert comes first.
    let mut rig = rig(&[], &[]);
    rig.side_load("a");
    rig.driver
        .grant(DEV, vec![Permission::NotchAlert], &*rig.timers)
        .unwrap();
    let calls = rig.call(DEV, 1, HostApi::NotchExpand, json!({ "duration": 1000 }));
    assert!(!alerted(&calls), "no page yet: {calls:?}");
    assert!(!replied(&rig, false), "waits for the first frame");
    assert!(alerted(&rig.render(DEV, 1, BOTH())), "shown with its page");
    assert!(replied(&rig, true));
    rig.advance(Duration::from_secs(1));
    rig.advance(SETTLE);

    // A hot reload is a new build: its alert isn't held to the last build's 30 s.
    let mut calls = rig.driver.reload(dev_code("b"), &*rig.timers).unwrap();
    calls.extend(rig.pump());
    rig.call(DEV, 2, HostApi::NotchExpand, json!({ "duration": 1000 }));
    let calls = rig.render(DEV, 2, BOTH());
    assert!(alerted(&calls), "{calls:?}");
}

#[test]
fn an_alert_from_on_load_of_a_plugin_without_a_page_is_refused_at_its_first_frame() {
    let mut rig = rig(&[], &[]);
    rig.side_load("a");
    rig.driver
        .grant(DEV, vec![Permission::NotchAlert], &*rig.timers)
        .unwrap();
    rig.call(DEV, 1, HostApi::NotchExpand, json!({}));
    rig.render(DEV, 1, json!({ "compactLeading": null }));
    assert!(replied(&rig, false));
}

#[test]
fn an_installed_plugin_s_restart_keeps_its_30_s_between_alerts() {
    let mut rig = rig(&[(alerter(), true, &["notch.alert"])], &[]);
    rig.render(B, 1, json!({ "expanded": null }));
    assert!(alerted(&rig.call(
        B,
        1,
        HostApi::NotchExpand,
        json!({ "duration": 1000 })
    )));
    rig.advance(Duration::from_secs(5));
    rig.from(B, 1, Outbound::Failed(JobError::OutOfMemory));
    rig.advance(Duration::from_secs(5));
    let generation = 2;
    rig.render(B, generation, json!({ "expanded": null }));
    let calls = rig.call(B, generation, HostApi::NotchExpand, json!({}));
    assert!(!alerted(&calls), "{calls:?}");
    assert!(replied(&rig, false), "the restarted copy was refused");
}

#[test]
fn a_refused_side_load_changes_nothing() {
    let mut rig = rig(&[], &[]);
    rig.side_load("a");
    let refused = rig
        .driver
        .side_load(dev_code("b"), BTreeMap::new(), &*rig.timers);
    assert!(matches!(refused, Err(SideLoadError::AlreadyLoaded(_))));
    assert!(matches!(
        rig.driver.reload(
            Code {
                manifest: "{}".to_owned(),
                ..dev_code("b")
            },
            &*rig.timers
        ),
        Err(SideLoadError::Invalid(_))
    ));
    assert!(matches!(
        rig.driver.unload(A, &*rig.timers),
        Err(SideLoadError::NotLoaded(_))
    ));
    assert_eq!(rig.may_alert(DEV), Some(false));
}

// ---- A new copy in the plugin's place (NOT-493) -------------------------------------------------

/// A hot reload, then a hot restart, of the side-loaded build: each runs a new copy.
fn reloads() -> [fn(&mut Rig, &str) -> Vec<HostCall>; 2] {
    [
        |rig, build| {
            let mut calls = rig.driver.reload(dev_code(build), &*rig.timers).unwrap();
            calls.extend(rig.pump());
            calls
        },
        |rig, build| {
            let restarted = rig
                .driver
                .restart_dev(dev_code(build), BTreeMap::new(), &*rig.timers);
            let mut calls = restarted.unwrap();
            calls.extend(rig.pump());
            calls
        },
    ]
}

impl Rig {
    /// Moves the pointer off the open panel and lets it collapse and settle.
    fn collapse(&mut self) -> Vec<HostCall> {
        let mut calls = self.pointer(PointerKind::Exit);
        calls.extend(self.advance(SETTLE));
        calls.extend(self.advance(SETTLE));
        calls
    }
}

/// A rig with the side-loaded build active, owning the compact slots and with its page.
fn dev_owner() -> Rig {
    let mut rig = rig(&[], &[]);
    rig.side_load("a");
    rig.call(DEV, 1, HostApi::NotchSetActive, json!(true));
    rig.render(DEV, 1, BOTH());
    rig
}

#[test]
fn a_reload_keeps_the_open_panel_on_the_plugin_s_page() {
    for reload in reloads() {
        let mut rig = dev_owner();
        rig.expand();
        let calls = reload(&mut rig, "b");
        assert_eq!(states(&calls), [], "the panel stays as it was");
        assert_eq!(rig.driver.stage().registry().pages(), [DEV]);
        let calls = rig.render(DEV, 2, BOTH());
        assert_eq!(renders(&calls), 1, "the new copy's page shows");
        assert_eq!(states(&calls), [], "{calls:?}");
        let frame = states(&rig.collapse())[0].clone();
        assert_eq!(frame.state, NotchState::Collapsing, "it was still open");
        assert_eq!(frame.visible.page.as_deref(), Some(DEV));
    }
}

#[test]
fn a_reload_keeps_the_compact_slots_with_the_plugin() {
    for reload in reloads() {
        let mut rig = dev_owner();
        let calls = reload(&mut rig, "b");
        assert_eq!(states(&calls), [], "the notch stays wide");
        let registry = rig.driver.stage().registry();
        assert_eq!(
            registry.compact_owner(),
            Some(DEV),
            "without a new setActive"
        );
        assert_eq!(renders(&rig.render(DEV, 2, BOTH())), 1);
    }
}

#[test]
fn a_new_build_without_a_page_moves_the_open_panel_on() {
    let mut rig = rig(&[(widget(B), true, &[])], &[]);
    rig.render(B, 1, json!({ "expanded": null }));
    rig.side_load("a");
    rig.call(DEV, 2, HostApi::NotchSetActive, json!(true));
    rig.render(DEV, 2, BOTH());
    rig.expand();
    rig.driver.reload(dev_code("b"), &*rig.timers).unwrap();
    rig.pump();
    let compact = json!({ "compactLeading": { "type": "Text", "props": { "value": "c" } } });
    let calls = rig.render(DEV, 3, compact.clone());
    let frame = states(&calls).pop().unwrap();
    assert_eq!(frame.state, OPEN, "a user panel stays open");
    assert_eq!(frame.visible.page.as_deref(), Some(B), "on the next page");
    assert_eq!(frame.visible.pages, [B]);

    // With no page left, it collapses.
    let mut rig = dev_owner();
    rig.expand();
    rig.driver.reload(dev_code("b"), &*rig.timers).unwrap();
    rig.pump();
    let calls = rig.render(DEV, 2, compact);
    assert_eq!(states(&calls).last().unwrap().state, NotchState::Collapsing);
}

#[test]
fn a_new_build_that_fails_to_load_goes_as_any_crash_does() {
    let mut rig = dev_owner();
    rig.expand();
    rig.driver.reload(dev_code("b"), &*rig.timers).unwrap();
    rig.pump();
    let calls = rig.from(DEV, 2, Outbound::Failed(JobError::OutOfMemory));
    assert_eq!(states(&calls).last().unwrap().state, NotchState::Collapsing);
    assert_eq!(rig.may_alert(DEV), None, "off the stage");
}

#[test]
fn an_alert_the_old_copy_queued_goes_with_it_and_the_new_copy_may_ask_again() {
    let mut rig = dev_owner();
    rig.driver
        .grant(DEV, vec![Permission::NotchAlert], &*rig.timers)
        .unwrap();
    rig.expand();
    rig.call(DEV, 1, HostApi::NotchExpand, json!({}));
    assert!(!replied(&rig, true) && !replied(&rig, false), "queued");
    rig.driver.reload(dev_code("b"), &*rig.timers).unwrap();
    rig.pump();
    rig.render(DEV, 2, BOTH());
    let calls = rig.collapse();
    assert!(!alerted(&calls), "the old copy's alert went: {calls:?}");
    let calls = rig.call(DEV, 2, HostApi::NotchExpand, json!({}));
    assert!(alerted(&calls), "{calls:?}");
}

#[test]
fn an_alert_panel_stays_open_through_a_reload_until_its_time_is_up() {
    let mut rig = dev_owner();
    rig.driver
        .grant(DEV, vec![Permission::NotchAlert], &*rig.timers)
        .unwrap();
    assert!(alerted(&rig.call(
        DEV,
        1,
        HostApi::NotchExpand,
        json!({ "duration": 4000 })
    )));
    let calls = reloads()[0](&mut rig, "b");
    assert_eq!(states(&calls), [], "still open");
    let calls = rig.render(DEV, 2, BOTH());
    assert_eq!(states(&calls), [], "its page came back with the new copy");
    let calls = rig.advance(Duration::from_secs(4));
    assert_eq!(states(&calls).last().unwrap().state, NotchState::Collapsing);
}

#[test]
fn a_side_load_over_the_installed_copy_takes_its_place_and_an_unload_gives_it_back() {
    let installed = manifest(DEV, "widget", "on-demand", &[]);
    let mut rig = rig(&[(installed, true, &[])], &[]);
    rig.call(DEV, 1, HostApi::NotchSetActive, json!(true));
    rig.render(DEV, 1, BOTH());
    rig.expand();
    assert_eq!(states(&rig.side_load("a")), []);
    assert_eq!(renders(&rig.render(DEV, 2, BOTH())), 1);
    let mut calls = rig.driver.unload(DEV, &*rig.timers).unwrap();
    calls.extend(rig.pump());
    assert_eq!(states(&calls), [], "the installed copy takes the page back");
    let mut calls = rig.render(DEV, 3, BOTH());
    // An installed copy keeps its last frame's time: at most 60 a second.
    calls.extend(rig.advance(Duration::from_millis(17)));
    assert_eq!(renders(&calls), 1);
}

impl Rig {
    /// The mounts, unmounts, `onExpand` and `onCollapse` called since `from` jobs.
    fn visibility_since(&self, from: usize) -> Vec<(String, Vec<Json>)> {
        let shown = ["mount", "unmount", "onExpand", "onCollapse"];
        let hooks = self.hooks_since(from).into_iter();
        hooks.filter(|(m, _)| shown.contains(&m.as_str())).collect()
    }
}

#[test]
fn a_new_copy_hears_on_expand_for_its_open_page_once_its_on_load_finishes() {
    for reload in reloads() {
        let mut rig = dev_owner();
        rig.expand();
        let from = rig.jobs();
        reload(&mut rig, "b");
        // Sent while it loads, a hook is dropped, so these reach the running copy.
        assert_eq!(
            rig.visibility_since(from),
            [
                hook("mount", vec![json!("expanded")]),
                hook("onExpand", vec![])
            ]
        );
        let calls = rig.collapse();
        assert_eq!(states(&calls).last().unwrap().state, NotchState::Idle);
    }
}

#[test]
fn a_new_copy_owning_the_compact_slots_hears_their_mounts_once_its_on_load_finishes() {
    for reload in reloads() {
        let mut rig = dev_owner();
        let from = rig.jobs();
        reload(&mut rig, "b");
        assert_eq!(
            rig.visibility_since(from),
            [
                hook("mount", vec![json!("compactLeading")]),
                hook("mount", vec![json!("compactTrailing")]),
            ]
        );
    }
}

#[test]
fn a_new_copy_hears_nothing_of_what_another_plugin_shows() {
    let mut rig = rig(&[(widget(B), true, &[])], &[]);
    rig.call(B, 1, HostApi::NotchSetActive, json!(true));
    rig.render(B, 1, BOTH());
    rig.side_load("a");
    rig.render(DEV, 2, BOTH());
    let from = rig.jobs();
    reloads()[0](&mut rig, "b");
    assert_eq!(rig.visibility_since(from), []);
    rig.expand();
    assert_eq!(rig.page().as_deref(), Some(B));
    let from = rig.jobs();
    reloads()[0](&mut rig, "c");
    assert_eq!(rig.visibility_since(from), [], "B's page is open");
}

#[test]
fn a_side_load_over_the_installed_copy_hears_on_expand_and_so_does_the_copy_given_back() {
    let installed = manifest(DEV, "widget", "on-demand", &[]);
    let mut rig = rig(&[(installed, true, &[])], &[]);
    rig.call(DEV, 1, HostApi::NotchSetActive, json!(true));
    rig.render(DEV, 1, BOTH());
    rig.expand();
    let expanded = [
        hook("mount", vec![json!("expanded")]),
        hook("onExpand", vec![]),
    ];
    let from = rig.jobs();
    rig.side_load("a");
    assert_eq!(rig.visibility_since(from), expanded);
    let from = rig.jobs();
    rig.driver.unload(DEV, &*rig.timers).unwrap();
    rig.pump();
    assert_eq!(rig.visibility_since(from), expanded);
}

#[test]
fn a_new_copy_whose_on_load_fails_hears_nothing() {
    /// The open page's plugin reloaded, with the fake answering its jobs with `outcomes`.
    fn reloaded(outcomes: Vec<Result<Json, JobError>>) -> (Rig, usize) {
        let mut rig = rig_on(&[], &[], MemoryPluginFiles::default(), outcomes);
        rig.side_load("a");
        rig.call(DEV, 1, HostApi::NotchSetActive, json!(true));
        rig.render(DEV, 1, BOTH());
        rig.expand();
        let from = rig.jobs();
        reloads()[0](&mut rig, "b");
        (rig, from)
    }
    // A dry run finds which answered job is the new copy's onLoad, to fail it.
    let (dry, _) = reloaded(Vec::new());
    let answered = dry.engine.jobs().into_iter();
    let answered: Vec<_> = answered
        .filter(|job| matches!(job, FakeJob::Load(_) | FakeJob::Call(..)))
        .collect();
    let on_loads = answered.iter().enumerate();
    let mut on_loads =
        on_loads.filter(|(_, job)| matches!(job, FakeJob::Call(m, _) if m == "onLoad"));
    let at = on_loads.nth(1).unwrap().0;
    let mut outcomes = vec![Ok(Json::Null); at];
    outcomes.push(Err(JobError::OutOfMemory));
    let (rig, from) = reloaded(outcomes);
    assert_eq!(rig.visibility_since(from), []);
    assert_eq!(rig.page(), None, "it crashed, so its page went");
}

// ---- An update with `keepPageOnUpdate` (NOT-507) ------------------------------------------------

/// A rig with the bundled `A` 1.0.0 installed, active, owning the compact slots, its page open.
fn installed_owner() -> (Rig, Arc<dyn KvStore>) {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.install_bundled(&bundled("1.0.0"), &offered);
    rig.approve(&[Permission::Storage]);
    rig.call(A, 1, HostApi::NotchSetActive, json!(true));
    rig.render(A, 1, BOTH());
    rig.expand();
    (rig, offered)
}

/// The bundled `A` 1.1.0 with `keepPageOnUpdate` set to `keep`.
fn update_keeping(keep: Json) -> Vec<u8> {
    let mut manifest = manifest(A, "widget", "on-demand", &["storage"]);
    manifest["version"] = json!("1.1.0");
    manifest["keepPageOnUpdate"] = keep;
    zip(&manifest)
}

#[test]
fn an_update_keeps_the_open_panel_on_the_plugin_s_page_by_default() {
    for keep in [json!(null), json!(true)] {
        let (mut rig, offered) = installed_owner();
        rig.install_bundled(&update_keeping(keep), &offered);
        let calls = rig.approve(&[Permission::Storage]);
        assert_eq!(states(&calls), [], "the panel stays as it was");
        assert_eq!(renders(&rig.render(A, 2, BOTH())), 1, "the new copy's page");
        let frame = states(&rig.collapse())[0].clone();
        assert_eq!(frame.state, NotchState::Collapsing, "it was still open");
        assert_eq!(frame.visible.page.as_deref(), Some(A));
    }
}

#[test]
fn an_update_that_turns_it_off_leaves_the_stage_as_a_stopped_plugin_does() {
    let (mut rig, offered) = installed_owner();
    rig.install_bundled(&update_keeping(json!(false)), &offered);
    let calls = rig.approve(&[Permission::Storage]);
    assert_eq!(
        states(&calls).last().unwrap().state,
        NotchState::Collapsing,
        "its page went, and with it the panel: {calls:?}"
    );
    let registry = rig.driver.stage().registry();
    assert_eq!(registry.compact_owner(), None, "the new copy starts afresh");
    assert!(registry.plugin(A).is_some(), "on the stage again");
}

#[test]
fn turning_it_off_changes_nothing_for_a_dev_reload() {
    let mut code = dev_code("a");
    let mut manifest: Json = serde_json::from_str(&code.manifest).unwrap();
    manifest["keepPageOnUpdate"] = json!(false);
    code.manifest = manifest.to_string();
    let mut rig = rig(&[], &[]);
    rig.driver
        .side_load(code.clone(), BTreeMap::new(), &*rig.timers)
        .unwrap();
    rig.pump();
    rig.call(DEV, 1, HostApi::NotchSetActive, json!(true));
    rig.render(DEV, 1, BOTH());
    rig.expand();
    let mut calls = rig.driver.reload(code, &*rig.timers).unwrap();
    calls.extend(rig.pump());
    assert_eq!(states(&calls), [], "the panel stays on its page");
    assert_eq!(rig.driver.stage().registry().pages(), [DEV]);
}

#[test]
fn an_update_that_turns_it_off_while_side_loaded_over_keeps_the_dev_copy_s_page() {
    let (mut rig, offered) = installed_owner();
    let mut code = dev_code("a");
    let mut manifest: Json = serde_json::from_str(&code.manifest).unwrap();
    manifest["id"] = json!(A);
    code.manifest = manifest.to_string();
    rig.driver
        .side_load(code, BTreeMap::new(), &*rig.timers)
        .unwrap();
    rig.pump();
    rig.render(A, 2, BOTH());
    rig.install_bundled(&update_keeping(json!(false)), &offered);
    let calls = rig.approve(&[Permission::Storage]);
    assert_eq!(states(&calls), [], "a developer's copy runs: {calls:?}");
}

#[test]
fn a_new_install_that_turns_it_off_leaves_no_mark_on_a_later_dev_reload() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.install_bundled(&update_keeping(json!(false)), &offered);
    rig.approve(&[Permission::Storage]);
    let timers = Arc::clone(&rig.timers);
    rig.driver.uninstall(A, &*timers).unwrap();
    rig.pump();
    let mut code = dev_code("a");
    let mut manifest: Json = serde_json::from_str(&code.manifest).unwrap();
    manifest["id"] = json!(A);
    code.manifest = manifest.to_string();
    rig.driver
        .side_load(code.clone(), BTreeMap::new(), &*rig.timers)
        .unwrap();
    rig.pump();
    rig.call(A, 2, HostApi::NotchSetActive, json!(true));
    rig.render(A, 2, BOTH());
    rig.expand();
    let mut calls = rig.driver.reload(code, &*rig.timers).unwrap();
    calls.extend(rig.pump());
    assert_eq!(states(&calls), [], "the panel stays on its page");
}

#[test]
fn a_driver_rebuilt_after_a_core_crash_carries_on_the_frame_sequence() {
    let frames = Sequence::default();
    let files = MemoryPluginFiles::default;
    let first = rig_numbering(&[], json!({}), files(), [], frames.clone());
    let before = states(&first.calls)[0].seq;
    let rebuilt = rig_numbering(&[], json!({}), files(), [], frames);
    let after = states(&rebuilt.calls)[0].seq;
    assert!(after.is_newer_than(before), "{after:?} after {before:?}");
}

// ---- Enable and disable (NOT-253) --------------------------------------------------------------

#[test]
fn enabling_a_plugin_starts_it_and_disabling_takes_it_off_the_stage() {
    let mut rig = rig(&[(widget(A), false, &[])], &[]);
    assert!(rig.driver.stage().registry().plugin(A).is_none());
    rig.driver.enable(A, &*rig.timers).unwrap();
    rig.pump();
    assert!(rig.driver.manager().registry().get(A).unwrap().enabled);
    assert!(rig.driver.stage().registry().plugin(A).is_some(), "loaded");

    rig.driver.disable(A, &*rig.timers).unwrap();
    rig.pump();
    assert!(!rig.driver.manager().registry().get(A).unwrap().enabled);
    assert!(rig.driver.stage().registry().plugin(A).is_none(), "gone");
}

#[test]
fn disabling_the_visible_page_s_plugin_moves_the_panel_on() {
    let mut rig = two_pages();
    rig.expand();
    let mut calls = rig.driver.disable(A, &*rig.timers).unwrap();
    calls.extend(rig.pump());
    let frame = states(&calls).pop().unwrap();
    assert_eq!(frame.visible.page.as_deref(), Some(B), "{calls:?}");
}

#[test]
fn enabling_or_disabling_a_plugin_that_is_not_installed_is_refused() {
    let mut rig = rig(&[], &[]);
    assert!(rig.driver.enable(A, &*rig.timers).is_err());
    assert!(rig.driver.disable(A, &*rig.timers).is_err());
}

#[test]
fn a_dev_load_side_loads_then_reloads_and_refuses_what_a_package_cant_hold() {
    let mut rig = rig(&[], &[]);
    let assets = |path: &str| std::collections::BTreeMap::from([(path.to_owned(), Vec::new())]);
    let loaded = rig
        .driver
        .load_dev(dev_code("a"), assets("assets/a.png"), &*rig.timers)
        .unwrap();
    assert!(loaded.is_empty(), "{loaded:?}");
    rig.pump();
    assert!(rig.may_alert(DEV).is_some(), "on the stage");
    rig.driver
        .load_dev(dev_code("b"), assets("assets/a.png"), &*rig.timers)
        .unwrap();
    let refused = rig
        .driver
        .load_dev(dev_code("c"), assets("notes.txt"), &*rig.timers)
        .unwrap_err();
    assert_eq!(
        refused.to_string(),
        PackageError::UnexpectedFile("notes.txt".into()).to_string()
    );
}

#[test]
fn a_dev_load_after_the_platform_changes_runs_as_the_new_os() {
    let mut rig = rig(&[], &[]);
    rig.driver.set_platform(Platform::Linux);
    rig.driver
        .load_dev(dev_code("a"), Default::default(), &*rig.timers)
        .unwrap();
    rig.pump();
    let platforms: Vec<Json> = (rig.engine.jobs().into_iter())
        .filter_map(|job| match job {
            FakeJob::Call(method, args) if method == "onLoad" => Some(args[0]["platform"].clone()),
            _ => None,
        })
        .collect();
    assert_eq!(platforms, [json!("linux")]);
}

// ---- Bundled plugins (spec §15.6) --------------------------------------------------------------

/// A bundled `A` of `version` that asks for `permissions`.
fn bundled_asking(version: &str, permissions: &[&str]) -> Vec<u8> {
    let mut manifest = manifest(A, "widget", "on-demand", permissions);
    manifest["version"] = json!(version);
    zip(&manifest)
}

/// A bundled `A` of `version` that asks for `storage`.
fn bundled(version: &str) -> Vec<u8> {
    bundled_asking(version, &["storage"])
}

/// A store that fails to load or to flush.
struct BrokenStore {
    loads: bool,
}

impl KvStore for BrokenStore {
    fn load(&self) -> Result<Entries, notcho_core::kv::KvError> {
        if self.loads {
            Ok(Entries::new())
        } else {
            Err(std::io::Error::other("unreadable").into())
        }
    }

    fn flush(&self, _: &Entries) -> Result<(), notcho_core::kv::KvError> {
        Err(std::io::Error::other("read-only").into())
    }
}

impl Rig {
    fn install_bundled(&mut self, package: &[u8], offered: &Arc<dyn KvStore>) -> Vec<HostCall> {
        let timers = Arc::clone(&self.timers);
        self.driver
            .install_bundled(package, Arc::clone(offered), false, &*timers);
        self.pump()
    }

    /// A standalone app's offer (spec §15.8): again while it isn't installed.
    fn offer_again(&mut self, package: &[u8], offered: &Arc<dyn KvStore>) -> Vec<HostCall> {
        let timers = Arc::clone(&self.timers);
        self.driver
            .install_bundled(package, Arc::clone(offered), true, &*timers);
        self.pump()
    }

    /// Every install prompt raised so far.
    fn prompts(&self) -> Vec<PermissionRequest> {
        let calls = self.host.calls().into_iter();
        calls
            .filter_map(|c| match c {
                HostCall::Prompt(request) => Some(request),
                _ => None,
            })
            .collect()
    }

    /// Answers the last prompt with `granted`.
    fn approve(&mut self, granted: &[Permission]) -> Vec<HostCall> {
        let request_id = self.prompts().last().expect("a prompt").id;
        let granted = granted.to_vec();
        let decision = PermissionDecision {
            request_id,
            granted,
        };
        let mut calls = self.send(HostEvent::PermissionDecision(decision));
        calls.extend(self.pump());
        calls
    }

    /// Cancels the last prompt.
    fn decline(&mut self) -> Vec<HostCall> {
        let request_id = self.prompts().last().expect("a prompt").id;
        self.send(HostEvent::PermissionCancelled { request_id })
    }

    /// `(id, version, enabled, granted)` of each installed plugin.
    fn installed(&self) -> Vec<(String, String, bool, Vec<Permission>)> {
        let plugins = self.driver.plugins().into_iter();
        plugins
            .map(|p| (p.id, p.version, p.enabled, p.granted))
            .collect()
    }

    fn errors(&self) -> Vec<String> {
        let records = self.logger.records().into_iter();
        records
            .filter(|r| r.level == Level::Error)
            .map(|r| r.message)
            .collect()
    }
}

fn installed_a(
    version: &str,
    granted: &[Permission],
) -> Vec<(String, String, bool, Vec<Permission>)> {
    vec![(A.to_owned(), version.to_owned(), true, granted.to_vec())]
}

fn memory_store() -> Arc<dyn KvStore> {
    Arc::new(MemoryKvStore::default())
}

#[test]
fn a_bundled_plugin_asks_for_its_permissions_like_any_other_with_none_ticked() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.install_bundled(&bundled("1.0.0"), &offered);
    let prompts = rig.prompts();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].plugin, A);
    assert_eq!(prompts[0].permissions, [Permission::Storage]);
    assert!(prompts[0].preselected.is_empty(), "nothing pre-ticked");
    assert!(prompts[0].replaces.is_none());
    assert!(rig.installed().is_empty(), "nothing before the answer");
    assert!(offered.load().unwrap().is_empty(), "not remembered yet");
}

#[test]
fn an_approved_bundled_plugin_is_installed_enabled_with_the_grants_chosen_and_remembered() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.install_bundled(&bundled_asking("1.0.0", &["storage", "openUrl"]), &offered);
    rig.approve(&[Permission::Storage]);
    assert_eq!(
        rig.installed(),
        installed_a("1.0.0", &[Permission::Storage])
    );
    assert!(rig.driver.stage().registry().plugin(A).is_some(), "started");
    assert_eq!(
        offered.load().unwrap(),
        Entries::from([(A.to_owned(), json!("1.0.0"))])
    );
}

#[test]
fn the_same_bundled_version_again_changes_nothing() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.install_bundled(&bundled("1.0.0"), &offered);
    rig.approve(&[Permission::Storage]);
    let jobs = rig.jobs();
    rig.install_bundled(&bundled("1.0.0"), &offered);
    assert_eq!(rig.prompts().len(), 1, "not asked again");
    assert_eq!(rig.jobs(), jobs, "not restarted");
    assert_eq!(
        rig.installed(),
        installed_a("1.0.0", &[Permission::Storage])
    );
}

#[test]
fn a_declined_bundled_plugin_is_never_offered_again_as_after_an_uninstall() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.install_bundled(&bundled("1.0.0"), &offered);
    rig.decline();
    assert!(rig.installed().is_empty());
    assert_eq!(offered.load().unwrap()[A], json!("1.0.0"), "remembered");
    rig.install_bundled(&bundled("1.0.0"), &offered);
    rig.install_bundled(&bundled("1.1.0"), &offered);
    assert_eq!(
        rig.prompts().len(),
        1,
        "not on the next launch nor an update"
    );
    assert_eq!(offered.load().unwrap()[A], json!("1.1.0"));
}

#[test]
fn a_bundled_prompt_left_unanswered_is_offered_again_at_the_next_launch() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.install_bundled(&bundled("1.0.0"), &offered);
    rig.advance(PROMPT_TIMEOUT);
    assert!(rig.installed().is_empty());
    assert!(offered.load().unwrap().is_empty(), "not an answer");
    rig.install_bundled(&bundled("1.0.0"), &offered);
    assert_eq!(rig.prompts().len(), 2, "asked again");
}

#[test]
fn a_bundled_plugin_the_user_uninstalled_is_never_installed_again() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.install_bundled(&bundled("1.0.0"), &offered);
    rig.approve(&[Permission::Storage]);
    let timers = Arc::clone(&rig.timers);
    rig.driver.uninstall(A, &*timers).unwrap();
    rig.pump();
    rig.advance(SETTLE);
    assert!(rig.installed().is_empty());
    rig.install_bundled(&bundled("1.0.0"), &offered);
    rig.install_bundled(&bundled("1.1.0"), &offered);
    assert!(
        rig.installed().is_empty(),
        "not on the next launch nor an update"
    );
    assert_eq!(rig.prompts().len(), 1);
    assert_eq!(offered.load().unwrap()[A], json!("1.1.0"));
}

#[test]
fn a_newer_bundled_version_asks_to_update_with_only_the_earlier_grants_ticked() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.install_bundled(&bundled("1.0.0"), &offered);
    rig.approve(&[Permission::Storage]);
    rig.install_bundled(&bundled_asking("1.1.0", &["storage", "openUrl"]), &offered);
    let update = rig.prompts().pop().unwrap();
    assert_eq!(update.replaces.map(|r| r.version), Some("1.0.0".to_owned()));
    assert_eq!(
        update.preselected,
        [Permission::Storage],
        "openUrl unticked"
    );
    rig.approve(&[Permission::Storage, Permission::OpenUrl]);
    assert_eq!(
        rig.installed(),
        installed_a("1.1.0", &[Permission::Storage, Permission::OpenUrl])
    );
    rig.set_grants(A, &[]);
    rig.install_bundled(&bundled("1.2.0"), &offered);
    let update = rig.prompts().pop().unwrap();
    assert!(
        update.preselected.is_empty(),
        "a revoked grant isn't ticked"
    );
    rig.decline();
    assert_eq!(rig.installed(), installed_a("1.1.0", &[]), "kept as it was");
    assert_eq!(offered.load().unwrap()[A], json!("1.2.0"));
}

#[test]
fn a_newer_version_the_user_installed_is_not_downgraded() {
    let mut newer = manifest(A, "widget", "on-demand", &["storage"]);
    newer["version"] = json!("2.0.0");
    let mut rig = rig(&[(newer, true, &["storage"])], &[]);
    let offered = memory_store();
    rig.install_bundled(&bundled("1.0.0"), &offered);
    assert!(rig.prompts().is_empty());
    assert_eq!(
        rig.installed(),
        installed_a("2.0.0", &[Permission::Storage])
    );
    assert_eq!(offered.load().unwrap()[A], json!("1.0.0"));
}

#[test]
fn a_corrupt_bundled_package_is_logged_and_installs_nothing() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.install_bundled(b"not a zip", &offered);
    assert!(rig.prompts().is_empty());
    assert!(offered.load().unwrap().is_empty());
    let errors = rig.errors();
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("bundled plugin not installed")),
        "{errors:?}"
    );
}

#[test]
fn a_bundled_install_that_fails_is_logged_and_offered_again_next_time() {
    let mut rig = rig(&[], &[]);
    let mut manifest = manifest(A, "widget", "on-demand", &[]);
    manifest["engines"] = json!({ "notcho": "^2.0.0" });
    let offered = memory_store();
    rig.install_bundled(&zip(&manifest), &offered);
    assert!(rig.prompts().is_empty());
    assert!(offered.load().unwrap().is_empty(), "not remembered");
    let errors = rig.errors();
    assert!(
        errors.iter().any(|e| e.contains("needs notcho ^2.0.0")),
        "{errors:?}"
    );
}

#[test]
fn a_store_that_cannot_be_read_asks_nothing_and_one_that_cannot_be_written_is_logged() {
    let mut rig = rig(&[], &[]);
    let unreadable: Arc<dyn KvStore> = Arc::new(BrokenStore { loads: false });
    rig.install_bundled(&bundled("1.0.0"), &unreadable);
    assert!(rig.prompts().is_empty());
    assert!(
        rig.errors().iter().any(|e| e.contains("unreadable")),
        "{:?}",
        rig.errors()
    );
    let read_only: Arc<dyn KvStore> = Arc::new(BrokenStore { loads: true });
    rig.install_bundled(&bundled("1.0.0"), &read_only);
    rig.approve(&[Permission::Storage]);
    assert_eq!(
        rig.installed(),
        installed_a("1.0.0", &[Permission::Storage])
    );
    assert!(
        rig.errors().iter().any(|e| e.contains("read-only")),
        "{:?}",
        rig.errors()
    );
}

#[test]
fn an_answer_to_an_install_the_user_opened_remembers_no_bundled_version() {
    let mut rig = rig(&[], &[]);
    let timers = Arc::clone(&rig.timers);
    rig.driver
        .install(&mut Cursor::new(bundled("1.0.0")), &*timers)
        .unwrap();
    rig.decline();
    let offered = memory_store();
    rig.install_bundled(&bundled("1.0.0"), &offered);
    assert_eq!(rig.prompts().len(), 2, "the bundled one still asks");
}

#[test]
fn a_standalone_app_offers_its_declined_plugin_again_while_it_isnt_installed() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.offer_again(&bundled("1.0.0"), &offered);
    rig.decline();
    assert_eq!(offered.load().unwrap()[A], json!("1.0.0"), "remembered");
    rig.offer_again(&bundled("1.0.0"), &offered);
    assert_eq!(rig.prompts().len(), 2, "asked again");
    rig.approve(&[Permission::Storage]);
    assert_eq!(
        rig.installed(),
        installed_a("1.0.0", &[Permission::Storage])
    );
    rig.offer_again(&bundled("1.0.0"), &offered);
    assert_eq!(rig.prompts().len(), 2, "not once installed");
}

#[test]
fn a_standalone_app_offers_a_plugin_declined_without_it_too() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.install_bundled(&bundled("1.0.0"), &offered);
    rig.decline();
    rig.offer_again(&bundled("1.1.0"), &offered);
    let prompt = rig.prompts().pop().unwrap();
    assert_eq!(rig.prompts().len(), 2);
    assert!(prompt.replaces.is_none(), "an install, not an update");
}

#[test]
fn a_standalone_app_asks_once_while_its_prompt_is_up() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.offer_again(&bundled("1.0.0"), &offered);
    rig.offer_again(&bundled("1.0.0"), &offered);
    rig.decline();
    assert_eq!(rig.prompts().len(), 1, "no second prompt queued");
}

#[test]
fn a_standalone_app_updates_its_installed_plugin_as_notcho_app_does() {
    let mut rig = rig(&[], &[]);
    let offered = memory_store();
    rig.offer_again(&bundled("1.0.0"), &offered);
    rig.approve(&[Permission::Storage]);
    rig.offer_again(&bundled("1.1.0"), &offered);
    let update = rig.prompts().pop().unwrap();
    assert_eq!(update.replaces.map(|r| r.version), Some("1.0.0".to_owned()));
    rig.decline();
    rig.offer_again(&bundled("1.1.0"), &offered);
    assert_eq!(
        rig.prompts().len(),
        2,
        "a declined update isn't asked again"
    );
    assert_eq!(
        rig.installed(),
        installed_a("1.0.0", &[Permission::Storage])
    );
}

/// What `notcho-ffi` checks before listing the installed plugins again (spec §15.6): frames,
/// ticks and events leave the registry's revision alone, and a crash that disables a plugin moves it.
#[test]
fn only_a_change_to_the_registry_moves_its_revision() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    let revision = rig.driver.manager().registry().revision();
    rig.render(
        A,
        1,
        json!({ "compact": { "type": "Text", "props": { "text": "1" } } }),
    );
    rig.pointer(PointerKind::Enter);
    rig.key(Key::Escape);
    rig.advance(Duration::from_millis(500));
    assert_eq!(rig.driver.manager().registry().revision(), revision);
    for generation in 1..=3 {
        rig.from(A, generation, Outbound::Failed(JobError::OutOfMemory));
        rig.advance(Duration::from_secs(10));
    }
    assert!(
        !rig.driver.manager().registry().get(A).unwrap().enabled,
        "crashes disabled it"
    );
    assert!(rig.driver.manager().registry().revision() > revision);
}

// ---- arbitration, for the simulator's panel (T-1106a) ---------------------------------------------

fn arbitrations(calls: &[HostCall]) -> Vec<Arbitration> {
    let arbitration = |call: &HostCall| match call {
        HostCall::Arbitration(arbitration) => Some(arbitration.clone()),
        _ => None,
    };
    calls.iter().filter_map(arbitration).collect()
}

#[test]
fn an_arbitrating_driver_sends_the_arbitration_when_it_changes_and_another_sends_none() {
    let mut quiet = rig(&[], &[]);
    assert!(arbitrations(&quiet.side_load("a")).is_empty());

    let mut rig = rig(&[], &[]);
    rig.driver.arbitrate();
    let inactive = PluginArbitration {
        plugin: DEV.to_owned(),
        compact: CompactOwnership::Inactive,
        alert: None,
    };
    let sent = arbitrations(&rig.side_load("a"));
    assert_eq!(sent.last().unwrap().plugins, [inactive]);
    assert!(
        arbitrations(&rig.advance(Duration::from_millis(10))).is_empty(),
        "unchanged"
    );
    let calls = rig.call(DEV, 1, HostApi::NotchSetActive, json!(true));
    let owner = &arbitrations(&calls)[0].plugins[0];
    assert_eq!(owner.compact, CompactOwnership::Owner);
}

#[test]
fn the_driver_hands_out_a_running_plugin_s_storage_for_the_simulator_s_editor() {
    let mut rig = rig(
        &[
            (manifest(A, "widget", "on-demand", &["storage"]), true, &[]),
            (widget(B), true, &[]),
        ],
        &[],
    );
    rig.pump();
    assert!(rig.driver.storage(B).is_none(), "B doesn't declare storage");
    assert!(rig.driver.storage("com.example.gone").is_none());
    let storage = rig.driver.storage(A).expect("A runs with storage");
    storage
        .set(
            notcho_protocol::bridge::StorageEntry {
                key: "count".into(),
                value: json!(1),
            },
            &*rig.timers,
        )
        .unwrap();
    let values = rig.driver.storage(A).unwrap().snapshot().values;
    assert_eq!(values["count"], json!(1));
}

// ---- Guest apps' plugins (T-2304, spec §15.8) ---------------------------------------------------

fn guest(id: &str) -> notcho_core::manager::Guest {
    notcho_core::manager::Guest {
        package: zip(&manifest(id, "widget", "on-demand", &["notch.alert"])),
        granted: vec![Permission::NotchAlert],
        store: Arc::new(MemoryKvStore::default()),
        app: "Pomodoro".to_owned(),
        license: None,
        device: None,
        open_license: Arc::new(|_| {}),
    }
}

#[test]
fn a_guest_plugin_goes_on_the_stage_with_its_grants_and_dropping_it_or_yielding_takes_it_off() {
    let mut rig = rig(&[], &[]);
    rig.driver.host_guest(guest(A), &*rig.timers).unwrap();
    rig.driver.host_guest(guest(B), &*rig.timers).unwrap();
    rig.pump();
    assert_eq!(rig.may_alert(A), Some(true), "the grant its app sent");
    assert_eq!(rig.driver.plugins()[0].from.as_deref(), Some("Pomodoro"));
    rig.driver.drop_guest(A, &*rig.timers).unwrap();
    rig.pump();
    assert_eq!(rig.may_alert(A), None, "off the stage");
    let refused = rig.driver.drop_guest(A, &*rig.timers);
    assert!(matches!(refused, Err(SideLoadError::NotLoaded(_))));
    let mut bad = guest(A);
    bad.package = b"x".to_vec();
    assert!(rig.driver.host_guest(bad, &*rig.timers).is_err());
    rig.driver.drop_guests(&*rig.timers);
    rig.pump();
    assert_eq!(rig.may_alert(B), None, "a yielding host keeps none");
    assert!(rig.driver.plugins().is_empty());
}

#[test]
fn a_held_driver_takes_its_plugins_off_the_stage_and_back() {
    let mut rig = rig(&[(widget(A), true, &[])], &[]);
    rig.pump();
    assert!(rig.may_alert(A).is_some());
    rig.driver.hold(true, &*rig.timers);
    rig.pump();
    assert_eq!(rig.may_alert(A), None, "a guest app draws nothing");
    rig.driver.hold(false, &*rig.timers);
    rig.pump();
    assert!(rig.may_alert(A).is_some(), "it hosts again");
}
