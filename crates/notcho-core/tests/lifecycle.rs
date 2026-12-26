//! The plugin lifecycle (spec §13.2, §12.3, §11.3): load order, the onLoad and onUnload limits,
//! crashes with backoff, strikes, and what a running plugin sends, driven through the fake engine.

use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::host::{HostCall, HostNotice, Severity, Url};
use notcho_core::kv::{Entries, KvError, KvStore, MemoryKvStore};
use notcho_core::lifecycle::{
    BACKOFF, CRASH_WINDOW, Crashes, Effect, Job, LOAD_TIMEOUT, Lifecycle, PluginEvent, Sent, Start,
    UNLOAD_TIMEOUT,
};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::network::Scope;
use notcho_core::permissions::Permissions;
use notcho_core::sandbox::{
    Answered, Done, FakeEngine, FakeJob, JobError, Load, Outbound, Outbox, Sandbox, ScriptEngine,
};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_protocol::bridge::{
    HostApi, HostCall as PluginCall, HostError, HostErrorName, HostOutcome, HostReply, LoadInfo,
};
use notcho_protocol::event::{RequestId, UiEvent};
use notcho_protocol::permission::Permission;
use notcho_protocol::tree::Mode;
use serde_json::{Value as Json, json};

const PLUGIN: &str = "com.example.counter";

fn info() -> LoadInfo {
    serde_json::from_value(json!({
        "plugin": { "id": PLUGIN, "version": "1.0.0" },
        "hostVersion": "1.0.0",
        "platform": "macos", "environment": "test",
        "features": [],
        "generation": 0,
        "storage": null,
        "granted": [],
        "preferences": {},
        "state": "compact",
        "display": {
            "id": "built-in",
            "bounds": { "x": 0.0, "y": 0.0, "width": 1512.0, "height": 982.0 },
            "scale": 2.0,
            "notch": null,
            "menuBarHeight": 32.0,
            "isBuiltin": true,
        },
    }))
    .expect("valid load info")
}

fn load(declared: Vec<Permission>) -> Load {
    Load {
        plugin: PLUGIN.to_owned(),
        bundle: "export default {}".to_owned(),
        declared,
        source_map: None,
    }
}

fn plain() -> Start {
    Start {
        load: load(vec![]),
        store: None,
        assets: None,
        info: info(),
        mode: Mode::Production,
        network: Scope::default(),
    }
}

fn with_store(store: Arc<dyn KvStore>, mut declared: Vec<Permission>) -> Start {
    declared.push(Permission::Storage);
    Start {
        load: load(declared),
        store: Some(store),
        assets: None,
        ..plain()
    }
}

type Posted = Arc<Mutex<Vec<PluginEvent>>>;

struct Rig {
    life: Lifecycle,
    script: Arc<dyn ScriptEngine>,
    engine: FakeEngine,
    posted: Posted,
    clock: Arc<VirtualClock>,
    timers: Arc<ClockScheduler>,
    permissions: Permissions,
    logger: Arc<CapturingLogger>,
}

impl Rig {
    fn new(outcomes: impl IntoIterator<Item = Result<Json, JobError>>) -> Self {
        let engine = FakeEngine::new(outcomes);
        Self::on(Arc::new(engine.clone()), engine)
    }

    fn on(engine: Arc<dyn ScriptEngine>, fake: FakeEngine) -> Self {
        let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
        let posted = Posted::default();
        let logger = Arc::new(CapturingLogger::new(Level::Debug));
        let life = Lifecycle::new(
            engine.clone(),
            {
                let posted = posted.clone();
                Arc::new(move |event| lock(&posted).push(event))
            },
            clock.clone(),
            logger.clone(),
        );
        Self {
            life,
            script: engine,
            engine: fake,
            posted,
            timers: Arc::new(ClockScheduler::new(clock.clone())),
            clock,
            permissions: Permissions::default(),
            logger,
        }
    }

    /// Builds the lifecycle again on the same engine and inbox, as a core crash does, sharing
    /// `generations`.
    fn rebuild(&mut self, generations: &Arc<AtomicU32>) {
        let posted = self.posted.clone();
        self.life = Lifecycle::new(
            self.script.clone(),
            Arc::new(move |event| lock(&posted).push(event)),
            self.clock.clone(),
            self.logger.clone(),
        )
        .with_generations(generations.clone());
    }

    /// Hands every posted event to the lifecycle, as the actor would.
    fn pump(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        loop {
            let events: Vec<_> = lock(&self.posted).drain(..).collect();
            if events.is_empty() {
                return effects;
            }
            for event in events {
                effects.extend(self.life.on_event(event, &self.permissions, &*self.timers));
            }
        }
    }

    fn start(&mut self, start: Start) -> Vec<Effect> {
        let mut effects = self.life.start(start, &*self.timers);
        effects.extend(self.pump());
        effects
    }

    fn stop(&mut self) -> Vec<Effect> {
        let mut effects = self.life.stop(PLUGIN, &*self.timers);
        effects.extend(self.pump());
        effects
    }

    /// Moves the clock on and fires the timers due, as the actor would.
    fn advance(&mut self, by: Duration) -> Vec<Effect> {
        self.clock.advance(by);
        let mut due = Vec::new();
        self.timers.fire_due(&mut |id| due.push(id));
        let mut effects = Vec::new();
        for id in due {
            let handled = self.life.on_timer(id, &*self.timers);
            effects.extend(handled.expect("every timer is the lifecycle's"));
        }
        effects.extend(self.pump());
        effects
    }

    fn send(&mut self, message: Outbound) -> Vec<Effect> {
        self.engine.send(message);
        self.pump()
    }

    fn call(&mut self, id: u64, api: HostApi, args: Json) -> Vec<Effect> {
        self.send(Outbound::Call {
            id: RequestId(id),
            api,
            args,
        })
    }

    fn dispatch(&mut self) -> Vec<Effect> {
        let event: UiEvent =
            serde_json::from_value(json!({ "revision": 1, "handler": "1.1" })).unwrap();
        self.life.dispatch(PLUGIN, &event, &mut self.permissions);
        self.pump()
    }

    fn grant(&mut self, granted: Vec<Permission>) {
        self.permissions.set_grants(PLUGIN, granted);
    }

    fn loads(&self) -> usize {
        let jobs = self.engine.jobs();
        jobs.iter()
            .filter(|j| matches!(j, FakeJob::Load(_)))
            .count()
    }

    fn last_job(&self) -> FakeJob {
        self.engine.jobs().pop().expect("a job")
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn threw(text: &str) -> Result<Json, JobError> {
    Err(JobError::Threw(text.to_owned()))
}

fn notices(effects: &[Effect]) -> Vec<HostNotice> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Port(HostCall::Notify(notice)) => Some(notice.clone()),
            _ => None,
        })
        .collect()
}

fn crashed(effects: &[Effect]) -> Option<bool> {
    effects.iter().find_map(|effect| match effect {
        Effect::Crashed {
            plugin, disabled, ..
        } if plugin == PLUGIN => Some(*disabled),
        _ => None,
    })
}

fn reply(id: u64, outcome: Result<Json, HostError>) -> FakeJob {
    FakeJob::Reply(RequestId(id), outcome)
}

fn refused(name: HostErrorName) -> impl Fn(&FakeJob) -> bool {
    move |job| matches!(job, FakeJob::Reply(_, Err(e)) if e.name == name)
}

// ---- Crash policy ----------------------------------------------------------------------------

#[test]
fn crashes_back_off_1_5_then_30_seconds_and_three_in_5_minutes_disable() {
    let mut crashes = Crashes::default();
    let minute = Duration::from_secs(60);
    assert_eq!(BACKOFF, [1, 5, 30].map(Duration::from_secs));
    assert_eq!(CRASH_WINDOW, 5 * minute);
    assert_eq!(crashes.record(Duration::ZERO), Some(BACKOFF[0]));
    assert_eq!(crashes.record(4 * minute), Some(BACKOFF[1]));
    // The first is exactly 5 minutes old: it no longer counts, so this third crash restarts.
    assert_eq!(crashes.record(5 * minute), Some(BACKOFF[2]));
    assert_eq!(crashes.record(20 * minute), Some(BACKOFF[2]), "capped");
    assert_eq!(crashes.record(21 * minute), Some(BACKOFF[2]));
    assert_eq!(crashes.record(24 * minute), None, "three within 5 minutes");
}

// ---- Loading ---------------------------------------------------------------------------------

#[test]
fn storage_loads_before_on_load_which_gets_the_load_info_with_its_snapshot() {
    let store = Arc::new(MemoryKvStore::default());
    store
        .flush(&Entries::from([("k".to_owned(), json!(1))]))
        .unwrap();
    let mut rig = Rig::new([]);
    assert_eq!(
        rig.start(with_store(store, vec![])),
        vec![
            Effect::Loaded(PLUGIN.to_owned()),
            Effect::Ready(PLUGIN.to_owned())
        ],
        "loaded, then its onLoad finished"
    );

    let mut expected = info();
    expected.generation = 1;
    expected.storage = Some(
        serde_json::from_value(json!({
            "values": { "k": 1 }, "quotaBytes": 5_242_880
        }))
        .unwrap(),
    );
    let FakeJob::Load(loaded) = &rig.engine.jobs()[0] else {
        panic!("the load first")
    };
    assert_eq!(loaded.declared, vec![Permission::Storage]);
    assert_eq!(
        rig.last_job(),
        FakeJob::Call(
            "onLoad".to_owned(),
            vec![serde_json::to_value(&expected).unwrap()]
        )
    );
    assert!(rig.life.is_running(PLUGIN));
    assert!(
        rig.advance(LOAD_TIMEOUT).is_empty(),
        "onLoad answered in time"
    );
}

#[test]
fn a_plugin_without_storage_gets_null_storage_and_starting_it_again_does_nothing() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    let FakeJob::Call(_, args) = rig.last_job() else {
        panic!("onLoad")
    };
    assert_eq!(args[0]["storage"], Json::Null);
    assert_eq!(rig.start(plain()), vec![]);
    assert_eq!(rig.loads(), 1);
}

struct Unreadable;

impl KvStore for Unreadable {
    fn load(&self) -> Result<Entries, KvError> {
        Err(KvError::UnsupportedVersion(9))
    }
    fn flush(&self, _: &Entries) -> Result<(), KvError> {
        unreachable!("an unreadable store is never flushed")
    }
}

#[test]
fn a_store_that_cant_be_read_fails_the_start_as_a_crash_without_a_sandbox() {
    let mut rig = Rig::new([]);
    let effects = rig.start(with_store(Arc::new(Unreadable), vec![]));
    assert_eq!(crashed(&effects), Some(false));
    assert_eq!(rig.loads(), 0);
    assert!(!rig.life.is_running(PLUGIN));
    let notice = &notices(&effects)[0];
    assert_eq!(notice.severity, Severity::Error);
    assert_eq!(notice.plugin.as_deref(), Some(PLUGIN));
    assert!(notice.message.contains("newer"), "{}", notice.message);
    assert!(
        notice.message.contains("restarts in 1 s"),
        "{}",
        notice.message
    );
}

#[test]
fn a_failed_load_is_a_crash_and_restarts_after_1_second() {
    let mut rig = Rig::new([threw("SyntaxError")]);
    let effects = rig.start(plain());
    assert_eq!(crashed(&effects), Some(false));
    assert!(!rig.life.is_running(PLUGIN));
    assert!(
        rig.advance(BACKOFF[0] - Duration::from_millis(1))
            .is_empty()
    );
    assert_eq!(rig.loads(), 1);
    rig.advance(Duration::from_millis(1));
    assert_eq!(rig.loads(), 2);
    let FakeJob::Call(_, args) = rig.last_job() else {
        panic!("onLoad")
    };
    assert_eq!(args[0]["generation"], 2, "each start is a new generation");
    assert!(rig.life.is_running(PLUGIN));
}

#[test]
fn a_crash_during_on_load_restarts_and_three_in_5_minutes_disable() {
    let mut rig = Rig::new([
        Ok(Json::Null),
        threw("boom"),
        Ok(Json::Null),
        Err(JobError::Interrupted),
        Ok(Json::Null),
        threw("boom"),
    ]);
    assert_eq!(crashed(&rig.start(plain())), Some(false));
    assert_eq!(crashed(&rig.advance(BACKOFF[0])), Some(false));
    assert!(
        rig.advance(BACKOFF[1] - Duration::from_millis(1))
            .is_empty()
    );
    let effects = rig.advance(Duration::from_millis(1));
    assert_eq!(crashed(&effects), Some(true));
    let notice = &notices(&effects)[0];
    assert!(notice.message.contains("disabled"), "{}", notice.message);
    assert!(notice.message.contains("boom"), "{}", notice.message);
    assert!(!rig.life.is_running(PLUGIN));
    assert!(
        rig.advance(Duration::from_secs(600)).is_empty(),
        "no restart"
    );
    assert_eq!(rig.loads(), 3);
}

/// A sandbox that loads and then never answers a call.
struct Silent(FakeEngine);

struct Hung;

impl Sandbox for Hung {
    fn call(&self, _: String, _: Vec<Json>, _: Answered) {}
    fn reply(&self, _: RequestId, _: Result<Json, HostError>) {}
    fn wake(&self) {}
}

impl ScriptEngine for Silent {
    fn start(&self, load: Load, loaded: Done, outbox: Outbox) -> Box<dyn Sandbox> {
        drop(self.0.start(load, loaded, outbox));
        Box::new(Hung)
    }
}

fn silent() -> Rig {
    let fake = FakeEngine::default();
    Rig::on(Arc::new(Silent(fake.clone())), fake)
}

#[test]
fn an_on_load_that_runs_past_5_seconds_is_a_crash() {
    let mut rig = silent();
    rig.start(plain());
    assert!(
        rig.advance(LOAD_TIMEOUT - Duration::from_millis(1))
            .is_empty()
    );
    let effects = rig.advance(Duration::from_millis(1));
    assert_eq!(crashed(&effects), Some(false));
    assert!(notices(&effects)[0].message.contains("5 s"));
    assert!(!rig.life.is_running(PLUGIN));
}

#[test]
fn an_event_from_a_crashed_sandbox_during_backoff_is_ignored() {
    let mut rig = Rig::new([threw("boom")]);
    rig.start(plain());
    for sent in [
        Sent::Outbound(Outbound::Failed(JobError::OutOfMemory)),
        Sent::Loaded(Ok(())),
        Sent::Answered(Job::OnLoad, Ok(Json::Null)),
    ] {
        let late = PluginEvent {
            plugin: PLUGIN.to_owned(),
            generation: 1,
            sent,
        };
        assert!(
            rig.life
                .on_event(late, &rig.permissions, &*rig.timers)
                .is_empty()
        );
    }
    let unknown = PluginEvent {
        plugin: "com.example.other".to_owned(),
        generation: 1,
        sent: Sent::Loaded(Ok(())),
    };
    assert!(
        rig.life
            .on_event(unknown, &rig.permissions, &*rig.timers)
            .is_empty()
    );
    rig.advance(BACKOFF[0]);
    assert!(rig.life.is_running(PLUGIN), "the restart still happens");
}

#[test]
fn disabling_during_backoff_cancels_the_restart() {
    let mut rig = Rig::new([threw("boom")]);
    rig.start(plain());
    assert_eq!(rig.stop(), vec![Effect::Stopped(PLUGIN.to_owned())]);
    assert!(rig.advance(Duration::from_secs(60)).is_empty());
    assert_eq!(rig.loads(), 1);
    assert_eq!(rig.stop(), vec![], "nothing left to stop");
}

#[test]
fn re_enabling_after_crashes_starts_the_counters_afresh() {
    let failures = [threw("1"), threw("2"), threw("3"), threw("4")];
    let mut rig = Rig::new(failures);
    rig.start(plain());
    rig.advance(BACKOFF[0]);
    assert_eq!(crashed(&rig.advance(BACKOFF[1])), Some(true));
    // The user re-enables it: a crash now is the first again.
    let effects = rig.start(plain());
    assert_eq!(crashed(&effects), Some(false));
    assert!(notices(&effects)[0].message.contains("restarts in 1 s"));
}

// ---- Running ---------------------------------------------------------------------------------

/// The one notice in `effects`: a warning that the plugin was interrupted, saying `why`.
fn interrupt_warning(effects: &[Effect], why: &str) {
    let notices = notices(effects);
    assert_eq!(notices.len(), 1, "{effects:?}");
    assert_eq!(notices[0].severity, Severity::Warning);
    assert_eq!(notices[0].plugin.as_deref(), Some(PLUGIN));
    assert_eq!(
        notices[0].message,
        format!("{PLUGIN} was interrupted: {why}")
    );
}

const RAN_OVER: &str = "it ran over its 50 ms of CPU time";

#[test]
fn three_interrupts_within_a_minute_suspend_and_a_restart_forgets_them() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    let interrupted = || Outbound::Failed(JobError::Interrupted);
    interrupt_warning(&rig.send(interrupted()), RAN_OVER);
    rig.advance(Duration::from_secs(60));
    interrupt_warning(&rig.send(interrupted()), RAN_OVER); // The first is a minute old.
    assert!(
        rig.send(interrupted()).is_empty(),
        "a second warning within a second is held"
    );
    let effects = rig.send(interrupted());
    assert!(effects.contains(&Effect::Suspended(PLUGIN.to_owned())));
    let notice = &notices(&effects)[0];
    assert_eq!(notices(&effects).len(), 1, "the suspension, not the strike");
    assert_eq!(notice.severity, Severity::Warning);
    assert!(notice.message.contains("suspended"), "{}", notice.message);
    assert!(!rig.life.is_running(PLUGIN));
    assert!(
        rig.advance(Duration::from_secs(60)).is_empty(),
        "no restart"
    );

    rig.start(plain());
    interrupt_warning(&rig.send(interrupted()), RAN_OVER);
    rig.send(interrupted());
    assert!(rig.life.is_running(PLUGIN));
}

#[test]
fn a_held_interrupt_warning_is_counted_in_the_next_notice() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    rig.send(Outbound::Failed(JobError::Interrupted));
    rig.send(Outbound::Failed(JobError::Threw("Error: boom".to_owned())));
    rig.advance(Duration::from_secs(1));
    interrupt_warning(
        &rig.send(Outbound::Failed(JobError::Interrupted)),
        &format!("{RAN_OVER} (and 1 more errors since the last notice)"),
    );
}

#[test]
fn an_interrupted_handler_is_a_strike_too() {
    let interrupted = || Err(JobError::Interrupted);
    let mut rig = Rig::new([Ok(Json::Null), Ok(Json::Null), interrupted(), interrupted()]);
    rig.start(plain());
    interrupt_warning(&rig.dispatch(), RAN_OVER);
    assert!(rig.dispatch().is_empty(), "held");
    rig.send(Outbound::Failed(JobError::Interrupted));
    assert!(!rig.life.is_running(PLUGIN));
}

#[test]
fn a_job_refused_by_the_cpu_bank_is_a_strike_too() {
    let mut rig = Rig::new([Ok(Json::Null), Ok(Json::Null), Err(JobError::Refused)]);
    rig.start(plain());
    // Reported, so a plugin that stops rendering for want of CPU time never goes quiet (T-1864).
    interrupt_warning(
        &rig.dispatch(),
        "it used more than its share of CPU time and must rest before it runs again",
    );
    assert!(
        rig.send(Outbound::Failed(JobError::Refused)).is_empty(),
        "held"
    );
    let effects = rig.send(Outbound::Failed(JobError::Interrupted));
    assert!(effects.contains(&Effect::Suspended(PLUGIN.to_owned())));
}

#[test]
fn running_out_of_memory_or_panicking_is_a_crash_reported_once() {
    for fatal in [JobError::OutOfMemory, JobError::Panicked] {
        let mut rig = Rig::new([Ok(Json::Null), Ok(Json::Null), Err(fatal.clone())]);
        rig.start(plain());
        let effects = rig.dispatch();
        assert_eq!(crashed(&effects), Some(false), "{fatal:?}");
        assert_eq!(notices(&effects).len(), 1);
        // What the stopped sandbox still sends is the same crash.
        assert!(rig.send(Outbound::Failed(JobError::Crashed)).is_empty());
        assert!(!rig.life.is_running(PLUGIN));
    }
}

#[test]
fn a_throw_is_a_plugin_error_that_keeps_it_running_and_its_last_tree() {
    let mut rig = Rig::new([Ok(Json::Null), Ok(Json::Null), threw("handler")]);
    rig.start(plain());
    let rendering = rig.send(Outbound::Failed(JobError::Threw("render".to_owned())));
    rig.clock.advance(Duration::from_secs(1));
    for effects in [rendering, rig.dispatch()] {
        assert_eq!(effects.len(), 1, "a notice and no frame: {effects:?}");
        let notice = &notices(&effects)[0];
        assert_eq!(notice.severity, Severity::Error);
        assert_eq!(notice.plugin.as_deref(), Some(PLUGIN));
    }
    assert!(rig.life.is_running(PLUGIN));
    assert!(rig.send(Outbound::Failed(JobError::Crashed)).is_empty());
}

fn throw(rig: &mut Rig, text: &str) -> Vec<String> {
    let effects = rig.send(Outbound::Failed(JobError::Threw(text.to_owned())));
    notices(&effects).into_iter().map(|n| n.message).collect()
}

#[test]
fn a_huge_error_is_cut_to_8_kb_in_its_notice() {
    let mut rig = Rig::new([Ok(Json::Null)]);
    rig.start(plain());
    // 8 KB falls inside the last "é" kept whole: one byte in front of it is "x".
    let huge = format!("x{}", "é".repeat(10 * 1024));
    let message = throw(&mut rig, &huge).remove(0);
    let kept = 8 * 1024 - 1;
    let expected = format!(
        "{PLUGIN} failed: {}… ({} more bytes)",
        &huge[..kept],
        huge.len() - kept
    );
    assert_eq!(message, expected, "cut at a character boundary");
    let fits = "x".repeat(8 * 1024);
    rig.clock.advance(Duration::from_secs(1));
    assert_eq!(throw(&mut rig, &fits), [format!("{PLUGIN} failed: {fits}")]);
}

#[test]
fn errors_past_one_a_second_are_counted_into_the_next_notice() {
    let mut rig = Rig::new([Ok(Json::Null)]);
    rig.start(plain());
    assert_eq!(throw(&mut rig, "a"), [format!("{PLUGIN} failed: a")]);
    for _ in 0..3 {
        assert!(throw(&mut rig, "b").is_empty(), "held back");
    }
    rig.clock.advance(Duration::from_millis(999));
    assert!(throw(&mut rig, "c").is_empty(), "still within the second");
    rig.clock.advance(Duration::from_millis(1));
    assert_eq!(
        throw(&mut rig, "d"),
        [format!(
            "{PLUGIN} failed: d (and 4 more errors since the last notice)"
        )]
    );
    rig.clock.advance(Duration::from_secs(1));
    assert_eq!(throw(&mut rig, "e"), [format!("{PLUGIN} failed: e")]);
}

#[test]
fn refused_frames_share_the_error_notice_rate() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    let refuse = |rig: &mut Rig| {
        let effects = rig.send(Outbound::render(json!({ "revision": "x" })));
        notices(&effects)
            .into_iter()
            .map(|n| n.message)
            .collect::<Vec<_>>()
    };
    let first = refuse(&mut rig);
    assert!(first[0].starts_with(&format!("{PLUGIN} rendered a frame that was refused: ")));
    assert!(
        throw(&mut rig, "a").is_empty(),
        "a throw in the same second is held"
    );
    assert!(refuse(&mut rig).is_empty(), "so is a second refused frame");
    rig.clock.advance(Duration::from_secs(1));
    let next = refuse(&mut rig);
    assert!(
        next[0].ends_with(" (and 2 more errors since the last notice)"),
        "{next:?}"
    );
}

#[test]
fn a_valid_frame_is_rendered_and_an_invalid_one_is_a_plugin_error() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    let frame = json!({ "revision": 3, "slots": {
        "compactLeading": { "type": "Text", "props": { "value": "hi" } },
    }});
    let effects = rig.send(Outbound::render(frame));
    let [Effect::Rendered(rendered)] = effects.as_slice() else {
        panic!("one frame: {effects:?}")
    };
    assert_eq!((rendered.plugin.as_str(), rendered.revision), (PLUGIN, 3));
    assert_eq!(rendered.slots.len(), 1);

    let effects = rig.send(Outbound::render(json!({ "revision": "x" })));
    assert_eq!(notices(&effects).len(), 1, "{effects:?}");
    assert_eq!(effects.len(), 1);
}

#[test]
fn a_frame_whose_revision_is_not_above_the_runs_last_is_refused() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    let render = |rig: &mut Rig, revision: u64| {
        let frame = json!({ "revision": revision, "slots": {} });
        rig.send(Outbound::render(frame))
    };
    assert!(matches!(
        render(&mut rig, 0).as_slice(),
        [Effect::Rendered(_)]
    ));
    let effects = render(&mut rig, 0);
    assert_eq!(
        notices(&effects)[0].message,
        format!("{PLUGIN} rendered a frame that was refused: revision 0 is not above the last, 0")
    );
    assert_eq!(effects.len(), 1, "a repeated revision 0 is not rendered");
    rig.clock.advance(Duration::from_secs(1));
    assert_eq!(
        notices(&render(&mut rig, 0)).len(),
        1,
        "an older one is refused too"
    );
    assert!(matches!(
        render(&mut rig, 2).as_slice(),
        [Effect::Rendered(_)]
    ));
    assert!(
        render(&mut rig, 1).is_empty(),
        "held back by the notice rate"
    );
    assert!(matches!(
        render(&mut rig, 3).as_slice(),
        [Effect::Rendered(_)]
    ));

    rig.stop();
    rig.start(plain());
    assert!(
        matches!(render(&mut rig, 0).as_slice(), [Effect::Rendered(_)]),
        "a new run counts again"
    );
}

#[test]
fn a_frame_with_an_unknown_field_drops_it_and_still_renders() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    let frame = json!({ "revision": 1, "sparkle": true, "slots": {
        "compactLeading": { "type": "Text", "props": { "value": "hi" } },
    }});
    let effects = rig.send(Outbound::render(frame));
    assert!(
        matches!(effects.as_slice(), [Effect::Rendered(_)]),
        "{effects:?}"
    );
}

#[test]
fn a_host_call_goes_through_the_permission_check_and_its_service() {
    let store = Arc::new(MemoryKvStore::default());
    let mut rig = Rig::new([]);
    rig.start(with_store(store.clone(), vec![]));
    let entry = json!({ "key": "k", "value": 2 });

    rig.call(1, HostApi::StorageSet, entry.clone());
    assert!(refused(HostErrorName::PermissionDeniedError)(
        &rig.last_job()
    ));

    rig.grant(vec![Permission::Storage]);
    assert!(rig.call(2, HostApi::StorageSet, entry).is_empty());
    assert_eq!(rig.last_job(), reply(2, Ok(Json::Null)));
    rig.advance(Duration::from_millis(250));
    assert_eq!(store.load().unwrap()["k"], 2, "flushed on its timer");
}

#[test]
fn fetch_is_refused_until_it_is_wired() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    assert!(rig.call(1, HostApi::Fetch, Json::Null).is_empty());
    assert!(refused(HostErrorName::TypeError)(&rig.last_job()));
}

#[test]
fn a_notch_call_that_passes_the_permission_check_goes_to_presentation() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    let effects = rig.call(1, HostApi::NotchSetActive, json!(true));
    let call = PluginCall {
        id: RequestId(1),
        api: HostApi::NotchSetActive,
        args: json!(true),
    };
    assert_eq!(
        effects,
        vec![Effect::Notch {
            plugin: PLUGIN.to_owned(),
            call
        }]
    );
    assert!(
        !matches!(rig.last_job(), FakeJob::Reply(..)),
        "presentation replies"
    );
}

#[test]
fn notch_expand_needs_notch_alert_declared_and_granted() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    assert!(rig.call(1, HostApi::NotchExpand, json!({})).is_empty());
    assert!(refused(HostErrorName::PermissionNotDeclaredError)(
        &rig.last_job()
    ));
    rig.stop();

    rig.start(Start {
        load: load(vec![Permission::NotchAlert]),
        ..plain()
    });
    assert!(rig.call(2, HostApi::NotchExpand, json!({})).is_empty());
    assert!(refused(HostErrorName::PermissionDeniedError)(
        &rig.last_job()
    ));
    rig.grant(vec![Permission::NotchAlert]);
    let effects = rig.call(3, HostApi::NotchExpand, json!({}));
    assert!(matches!(effects.as_slice(), [Effect::Notch { .. }]));
}

#[test]
fn a_reply_reaches_the_plugin_unless_it_stopped() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    let answer = |id| HostReply {
        id: RequestId(id),
        outcome: HostOutcome::Ok(json!(true)),
    };
    rig.life.reply(PLUGIN, answer(1));
    assert_eq!(rig.last_job(), reply(1, Ok(json!(true))));
    rig.stop();
    let jobs = rig.engine.jobs().len();
    rig.life.reply(PLUGIN, answer(2));
    assert_eq!(rig.engine.jobs().len(), jobs);
}

#[test]
fn a_handler_is_a_user_gesture_for_gated_calls() {
    let mut rig = Rig::new([]);
    rig.start(Start {
        load: load(vec![Permission::OpenUrl]),
        ..plain()
    });
    rig.grant(vec![Permission::OpenUrl]);
    let url = json!("https://notcho.dev");
    assert!(rig.call(1, HostApi::OpenUrl, url.clone()).is_empty());
    assert!(refused(HostErrorName::GestureRequiredError)(
        &rig.last_job()
    ));

    rig.dispatch();
    let FakeJob::Call(method, args) = rig.last_job() else {
        panic!("dispatch")
    };
    assert_eq!(method, "dispatch");
    assert_eq!(
        args,
        vec![json!({ "revision": 1, "handler": "1.1", "value": null })]
    );
    let effects = rig.call(2, HostApi::OpenUrl, url);
    let expected = Url::parse("https://notcho.dev").unwrap();
    assert_eq!(effects, vec![Effect::Port(HostCall::Open(expected))]);
    assert_eq!(rig.last_job(), reply(2, Ok(Json::Null)));
}

#[test]
fn a_clipboard_read_is_answered_when_the_host_answers_unless_the_plugin_stopped() {
    let mut rig = Rig::new([]);
    rig.start(Start {
        load: load(vec![Permission::ClipboardRead]),
        ..plain()
    });
    rig.grant(vec![Permission::ClipboardRead]);
    rig.dispatch();
    let effects = rig.call(7, HostApi::ClipboardReadText, Json::Null);
    let [Effect::Port(HostCall::ReadText(request))] = effects.as_slice() else {
        panic!("a host read: {effects:?}")
    };
    rig.life.on_clipboard_text(
        RequestId(request.0),
        Some("copied".to_owned()),
        &*rig.timers,
    );
    assert_eq!(rig.last_job(), reply(7, Ok(json!("copied"))));

    rig.dispatch();
    rig.call(8, HostApi::ClipboardReadText, Json::Null);
    rig.stop();
    let jobs = rig.engine.jobs().len();
    rig.advance(Duration::from_secs(5)); // the read times out
    assert_eq!(
        rig.engine.jobs().len(),
        jobs,
        "no reply to a stopped plugin"
    );
    rig.life
        .on_clipboard_text(RequestId(99), None, &*rig.timers);
    assert_eq!(
        rig.engine.jobs().len(),
        jobs,
        "an unknown request is ignored"
    );
}

#[test]
fn a_clipboard_read_that_times_out_answers_empty() {
    let mut rig = Rig::new([]);
    rig.start(Start {
        load: load(vec![Permission::ClipboardRead]),
        ..plain()
    });
    rig.grant(vec![Permission::ClipboardRead]);
    rig.dispatch();
    rig.call(3, HostApi::ClipboardReadText, Json::Null);
    rig.advance(Duration::from_secs(5));
    assert_eq!(rig.last_job(), reply(3, Ok(json!(""))));
}

#[test]
fn dispatching_to_a_plugin_that_isnt_running_does_nothing() {
    let mut rig = Rig::new([]);
    assert!(rig.dispatch().is_empty());
    assert!(rig.engine.jobs().is_empty());
}

#[test]
fn did_wake_wakes_every_sandbox() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    rig.life.wake();
    assert_eq!(rig.last_job(), FakeJob::Wake);
}

#[test]
fn a_timer_that_isnt_the_lifecycles_is_left_to_others() {
    let rig = Rig::new([]);
    let id = rig.timers.set_timeout(Duration::from_secs(1));
    let mut life = rig.life;
    assert_eq!(life.on_timer(id, &*rig.timers), None);
}

// ---- Stopping --------------------------------------------------------------------------------

#[test]
fn stopping_calls_on_unload_flushes_storage_and_reports_it_stopped() {
    let store = Arc::new(MemoryKvStore::default());
    let mut rig = Rig::new([]);
    rig.start(with_store(store.clone(), vec![]));
    rig.grant(vec![Permission::Storage]);
    rig.call(1, HostApi::StorageSet, json!({ "key": "k", "value": 1 }));

    let effects = rig.stop();
    assert_eq!(effects, vec![Effect::Stopped(PLUGIN.to_owned())]);
    assert!(matches!(rig.last_job(), FakeJob::Call(m, _) if m == "onUnload"));
    assert_eq!(store.load().unwrap()["k"], 1, "flushed at once");
    assert!(!rig.life.is_running(PLUGIN));
    assert!(rig.advance(Duration::from_secs(1)).is_empty());
}

#[test]
fn an_on_unload_that_throws_still_stops_the_plugin() {
    let mut rig = Rig::new([Ok(Json::Null), Ok(Json::Null), threw("bye")]);
    rig.start(plain());
    assert_eq!(rig.stop(), vec![Effect::Stopped(PLUGIN.to_owned())]);
}

#[test]
fn an_on_unload_that_hangs_is_cut_off_after_1_second() {
    let mut rig = silent();
    rig.start(plain());
    rig.life.on_event(
        PluginEvent {
            plugin: PLUGIN.to_owned(),
            generation: 1,
            sent: Sent::Answered(Job::OnLoad, Ok(Json::Null)),
        },
        &rig.permissions,
        &*rig.timers,
    );
    assert!(rig.stop().is_empty());
    assert!(rig.life.is_running(PLUGIN), "onUnload runs");
    assert!(rig.stop().is_empty(), "asking again changes nothing");
    assert!(
        rig.advance(UNLOAD_TIMEOUT - Duration::from_millis(1))
            .is_empty()
    );
    let effects = rig.advance(Duration::from_millis(1));
    assert_eq!(effects, vec![Effect::Stopped(PLUGIN.to_owned())]);
    assert!(!rig.life.is_running(PLUGIN));
}

#[test]
fn stopping_a_loading_plugin_stops_it_at_once() {
    let mut rig = silent();
    rig.start(plain());
    assert_eq!(rig.stop(), vec![Effect::Stopped(PLUGIN.to_owned())]);
    assert!(
        rig.advance(LOAD_TIMEOUT).is_empty(),
        "no onLoad deadline left"
    );
}

#[test]
fn a_fatal_error_while_unloading_finishes_the_stop() {
    let mut rig = silent();
    rig.start(plain());
    rig.life.on_event(
        PluginEvent {
            plugin: PLUGIN.to_owned(),
            generation: 1,
            sent: Sent::Answered(Job::OnLoad, Ok(Json::Null)),
        },
        &rig.permissions,
        &*rig.timers,
    );
    rig.stop();
    let effects = rig.life.on_event(
        PluginEvent {
            plugin: PLUGIN.to_owned(),
            generation: 1,
            sent: Sent::Outbound(Outbound::Failed(JobError::OutOfMemory)),
        },
        &rig.permissions,
        &*rig.timers,
    );
    assert_eq!(effects, vec![Effect::Stopped(PLUGIN.to_owned())]);
}

#[test]
fn job_errors_read_as_text_in_notices() {
    let texts = [
        (JobError::Threw("Error: x".to_owned()), "Error: x"),
        (
            JobError::NoDefaultExport,
            "the bundle has no default export",
        ),
        (
            JobError::NotAPluginDefinition,
            "the default export isn't a plugin definition",
        ),
        (
            JobError::Unsettled,
            "the bundle's top-level await didn't settle",
        ),
        (JobError::Interrupted, "it ran over its 50 ms of CPU time"),
        (JobError::OutOfMemory, "it ran out of memory"),
        (JobError::Panicked, "its sandbox failed (a bug in notcho)"),
        (JobError::Crashed, "its sandbox had stopped"),
    ];
    for (error, text) in texts {
        assert_eq!(error.to_string(), text);
    }
}

/// Answers `plugin`'s `onLoad`, which makes it ready once.
fn answer_on_load(rig: &mut Rig, plugin: &str, generation: u32) -> Vec<Effect> {
    let event = PluginEvent {
        plugin: plugin.to_owned(),
        generation,
        sent: Sent::Answered(Job::OnLoad, Ok(Json::Null)),
    };
    rig.life.on_event(event, &rig.permissions, &*rig.timers)
}

#[test]
fn a_second_on_load_answer_changes_nothing() {
    let mut rig = silent();
    rig.start(plain());
    let ready = vec![Effect::Ready(PLUGIN.to_owned())];
    assert_eq!(
        answer_on_load(&mut rig, PLUGIN, 1),
        ready,
        "it hears hooks now"
    );
    assert_eq!(answer_on_load(&mut rig, PLUGIN, 1), []);
    assert!(rig.stop().is_empty(), "running, so onUnload runs");
}

#[test]
fn three_strikes_while_unloading_finish_the_stop() {
    let mut rig = silent();
    rig.start(plain());
    answer_on_load(&mut rig, PLUGIN, 1);
    rig.stop();
    let strike = || PluginEvent {
        plugin: PLUGIN.to_owned(),
        generation: 1,
        sent: Sent::Outbound(Outbound::Failed(JobError::Interrupted)),
    };
    interrupt_warning(
        &rig.life.on_event(strike(), &rig.permissions, &*rig.timers),
        RAN_OVER,
    );
    assert!(
        rig.life
            .on_event(strike(), &rig.permissions, &*rig.timers)
            .is_empty(),
        "held"
    );
    let effects = rig.life.on_event(strike(), &rig.permissions, &*rig.timers);
    assert_eq!(effects, vec![Effect::Stopped(PLUGIN.to_owned())]);
}

#[test]
fn one_plugin_crashing_leaves_the_others_running() {
    const OTHER: &str = "com.example.alpha";
    let mut rig = silent();
    rig.start(plain());
    rig.advance(Duration::from_secs(1));
    let mut other = plain();
    other.load.plugin = OTHER.to_owned();
    rig.start(other);
    let effects = rig.advance(LOAD_TIMEOUT - Duration::from_secs(1));
    assert_eq!(crashed(&effects), Some(false), "{PLUGIN}'s onLoad ran out");
    assert!(rig.life.is_running(OTHER));
    answer_on_load(&mut rig, OTHER, 2);
    assert_eq!(
        rig.advance(Duration::from_secs(1)),
        vec![Effect::Loaded(PLUGIN.to_owned())],
        "{OTHER} loaded in time; {PLUGIN} restarted"
    );
}

// ---- UI events (T-807d) ----------------------------------------------------------------------

const OTHER: &str = "com.example.other";

fn button(handler: &str) -> Json {
    json!({ "type": "Button", "props": { "label": "Go" }, "handlers": { "onPress": handler } })
}

fn ui_event(revision: u64, handler: &str) -> UiEvent {
    serde_json::from_value(json!({ "revision": revision, "handler": handler })).unwrap()
}

impl Rig {
    /// Starts `plugin`, which the fake loads at once, as the latest sandbox.
    fn run(&mut self, plugin: &str) {
        let mut start = plain();
        start.load.plugin = plugin.to_owned();
        self.start(start);
    }

    fn render(&mut self, revision: u64, slots: Json) {
        let effects = self.send(Outbound::render(
            json!({ "revision": revision, "slots": slots }),
        ));
        assert!(
            matches!(effects.as_slice(), [Effect::Rendered(_)]),
            "{effects:?}"
        );
    }

    /// Sends a UI event; returns the event the sandbox's `dispatch` got, if any.
    fn click(&mut self, revision: u64, handler: &str) -> Option<Json> {
        let jobs = self.engine.jobs().len();
        self.life
            .on_ui_event(&ui_event(revision, handler), &mut self.permissions);
        self.pump();
        let jobs = self.engine.jobs().split_off(jobs);
        match jobs.as_slice() {
            [] => None,
            [FakeJob::Call(method, args)] if method == "dispatch" => Some(args[0].clone()),
            other => panic!("unexpected jobs: {other:?}"),
        }
    }

    fn has_gesture(&self, plugin: &str) -> bool {
        let now = self.clock.monotonic();
        let api = HostApi::OpenUrl;
        self.permissions
            .check(plugin, &[Permission::OpenUrl], api, now)
            .is_ok()
    }

    fn dropped(&self, handler: &str) -> bool {
        self.logger
            .records()
            .iter()
            .any(|r| r.level == Level::Debug && r.message.contains(&format!("`{handler}`")))
    }
}

#[test]
fn a_ui_event_goes_to_the_plugin_whose_frame_had_its_handler_as_a_user_gesture() {
    let mut rig = Rig::new([]);
    rig.run(PLUGIN);
    rig.render(1, json!({ "expanded": button("1.1") }));
    rig.run(OTHER);
    rig.render(1, json!({ "expanded": button("2.1") }));
    for plugin in [PLUGIN, OTHER] {
        rig.permissions
            .set_grants(plugin, vec![Permission::OpenUrl]);
    }

    let got = rig.click(1, "2.1");
    assert_eq!(
        got,
        Some(json!({ "revision": 1, "handler": "2.1", "value": null }))
    );
    assert!(rig.has_gesture(OTHER));
    assert!(!rig.has_gesture(PLUGIN));

    assert!(rig.click(1, "1.1").is_some());
    assert!(rig.has_gesture(PLUGIN));
}

#[test]
fn a_pressable_inside_a_stack_presses_as_a_user_gesture_like_a_button() {
    let mut rig = Rig::new([]);
    rig.run(PLUGIN);
    let pressable = json!({ "type": "Pressable", "handlers": { "onPress": "1.1" },
        "children": [{ "type": "Text", "props": { "value": "Focus" } }] });
    rig.render(
        1,
        json!({ "expanded": { "type": "Stack", "children": [pressable] } }),
    );
    rig.permissions
        .set_grants(PLUGIN, vec![Permission::OpenUrl]);
    assert!(!rig.has_gesture(PLUGIN));
    let got = rig.click(1, "1.1");
    assert_eq!(
        got,
        Some(json!({ "revision": 1, "handler": "1.1", "value": null }))
    );
    assert!(rig.has_gesture(PLUGIN), "the 1 s gesture window (§10.3)");
}

#[test]
fn an_unknown_handler_is_debug_logged_and_dropped() {
    let mut rig = Rig::new([]);
    rig.run(PLUGIN);
    rig.render(1, json!({ "expanded": button("1.1") }));
    assert_eq!(rig.click(1, "1.9"), None);
    assert!(rig.dropped("1.9"));
    assert!(!rig.dropped("1.1"));
}

#[test]
fn an_event_for_a_stopped_plugin_is_dropped() {
    let mut rig = Rig::new([]);
    rig.run(PLUGIN);
    rig.render(1, json!({ "expanded": button("1.1") }));
    rig.stop();
    assert!(!rig.life.is_running(PLUGIN));
    assert_eq!(rig.click(1, "1.1"), None);
    assert!(rig.dropped("1.1"));
}

#[test]
fn an_event_from_before_a_restart_is_dropped() {
    let mut rig = Rig::new([]);
    rig.run(PLUGIN);
    rig.render(1, json!({ "expanded": button("1.1") }));
    let effects = rig.send(Outbound::Failed(JobError::OutOfMemory));
    assert_eq!(crashed(&effects), Some(false));
    rig.advance(BACKOFF[0]);
    assert_eq!(rig.click(1, "1.1"), None, "the old generation's handler");
    rig.render(1, json!({ "expanded": button("2.1") }));
    assert!(rig.click(1, "2.1").is_some());
}

#[test]
fn a_lifecycle_rebuilt_after_a_core_crash_carries_on_the_generations() {
    let generations = Arc::new(AtomicU32::default());
    let mut rig = Rig::new([]);
    rig.rebuild(&generations);
    rig.start(plain());
    // The core crashed: its logic, this lifecycle included, is built again.
    rig.rebuild(&generations);
    rig.start(plain());
    let FakeJob::Call(_, args) = rig.last_job() else {
        panic!("onLoad")
    };
    assert_eq!(args[0]["generation"], 2);
    let late = PluginEvent {
        plugin: PLUGIN.to_owned(),
        generation: 1,
        sent: Sent::Outbound(Outbound::Failed(JobError::OutOfMemory)),
    };
    let effects = rig.life.on_event(late, &rig.permissions, &*rig.timers);
    assert!(
        effects.is_empty(),
        "the crashed core's sandbox: {effects:?}"
    );
    assert!(rig.life.is_running(PLUGIN));
}

#[test]
fn only_handlers_of_the_latest_tree_in_each_slot_are_routed() {
    let mut rig = Rig::new([]);
    rig.run(PLUGIN);
    let stack = json!({ "type": "Stack", "children": [button("1.1"), button("1.2")] });
    rig.render(1, json!({ "expanded": stack }));
    let text = json!({ "type": "Text", "props": { "value": "hi" } });
    rig.render(2, json!({ "compactLeading": text }));
    assert!(
        rig.click(2, "1.1").is_some(),
        "a slot left out keeps its tree"
    );

    rig.render(3, json!({ "expanded": button("1.2") }));
    assert_eq!(rig.click(3, "1.1"), None, "rendered away");
    let older = rig.click(1, "1.2").expect("still in the tree");
    assert_eq!(older["revision"], 1, "the plugin judges an older revision");

    rig.render(4, json!({ "expanded": null }));
    assert_eq!(rig.click(4, "1.2"), None, "unmounted");
}

#[test]
fn a_handler_named_for_another_plugins_generation_is_not_routed_to_it() {
    let mut rig = Rig::new([]);
    rig.run(PLUGIN);
    rig.run(OTHER);
    rig.render(1, json!({ "expanded": button("1.1") }));
    rig.permissions
        .set_grants(PLUGIN, vec![Permission::OpenUrl]);
    assert_eq!(rig.click(1, "1.1"), None);
    assert!(
        !rig.has_gesture(PLUGIN),
        "no gesture for a plugin that didn't render it"
    );
}

// ---- Driver hooks (T-807e) -------------------------------------------------------------------

fn loaded(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|e| **e == Effect::Loaded(PLUGIN.to_owned()))
        .count()
}

#[test]
fn a_loaded_bundle_says_so_before_on_load_and_again_on_each_restart() {
    let mut rig = Rig::new([Ok(Json::Null), threw("boom")]);
    let effects = rig.start(plain());
    assert_eq!(loaded(&effects), 1, "{effects:?}");
    assert_eq!(
        crashed(&effects),
        Some(false),
        "onLoad threw after the load"
    );
    let effects = rig.advance(BACKOFF[0]);
    assert_eq!(loaded(&effects), 1, "the restart loads again: {effects:?}");
}

#[test]
fn a_failed_load_says_nothing_loaded() {
    let mut rig = Rig::new([threw("SyntaxError")]);
    assert_eq!(loaded(&rig.start(plain())), 0);
}

#[test]
fn hooks_reach_a_running_plugin_only_and_a_failing_one_counts_like_a_failed_job() {
    let mut rig = Rig::new([Ok(Json::Null), Ok(Json::Null)]);
    rig.life.call_hook(PLUGIN, "onExpand", vec![]);
    assert_eq!(rig.engine.jobs().len(), 0, "not started");
    rig.start(plain());
    rig.life.call_hook(PLUGIN, "onExpand", vec![json!(1)]);
    assert_eq!(
        rig.last_job(),
        FakeJob::Call("onExpand".to_owned(), vec![json!(1)])
    );
    assert!(rig.pump().is_empty(), "an answered hook asks nothing");

    let mut rig = Rig::new([Ok(Json::Null), Ok(Json::Null), threw("hook failed")]);
    rig.start(plain());
    rig.life.call_hook(PLUGIN, "onCollapse", vec![]);
    let notice = &notices(&rig.pump())[0];
    assert!(notice.message.contains("hook failed"), "{}", notice.message);
}

#[test]
fn a_hook_waits_while_the_plugin_loads_and_unloads() {
    // onLoad is never answered: the fake answers only `Ok(null)` once the script runs out, so a
    // stop puts it in onUnload; neither loading nor unloading takes a hook.
    let mut rig = Rig::new([]);
    rig.life.start(plain(), &*rig.timers);
    let jobs = rig.engine.jobs().len();
    rig.life.call_hook(PLUGIN, "onExpand", vec![]);
    rig.life.broadcast("onStateChange", &json!("peek"));
    assert_eq!(rig.engine.jobs().len(), jobs, "still loading");
}

#[test]
fn a_broadcast_reaches_every_running_plugin() {
    let mut rig = Rig::new([]);
    rig.start(plain());
    rig.life.broadcast("onStateChange", &json!("expanded"));
    assert_eq!(
        rig.last_job(),
        FakeJob::Call("onStateChange".to_owned(), vec![json!("expanded")])
    );
}

// ---- Grants at run time (T-809, spec §13.1) ---------------------------------------------------

const ALERT: Permission = Permission::NotchAlert;
const OPEN: Permission = Permission::OpenUrl;

fn declaring(declared: Vec<Permission>) -> Start {
    Start {
        load: load(declared),
        ..plain()
    }
}

impl Rig {
    /// Changes the grants, then tells the plugin, as `Manager::grant` does.
    fn regrant(&mut self, granted: Vec<Permission>) {
        self.grant(granted);
        self.life.tell_grants(PLUGIN, &self.permissions);
        self.pump();
    }

    /// Every `onPermissionsChange` the plugin heard, in order.
    fn told(&self) -> Vec<Json> {
        let jobs = self.engine.jobs();
        jobs.into_iter()
            .filter_map(|job| match job {
                FakeJob::Call(m, args) if m == "onPermissionsChange" => Some(args[0].clone()),
                _ => None,
            })
            .collect()
    }

    fn granted_at_load(&self) -> Vec<Json> {
        let jobs = self.engine.jobs();
        jobs.into_iter()
            .filter_map(|job| match job {
                FakeJob::Call(m, args) if m == "onLoad" => Some(args[0]["granted"].clone()),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn the_load_info_carries_what_the_plugin_declares_and_was_granted() {
    let mut rig = Rig::new([]);
    rig.grant(vec![Permission::Storage, OPEN, ALERT]);
    rig.start(declaring(vec![ALERT, OPEN, Permission::Network]));
    assert_eq!(rig.granted_at_load(), [json!(["notch.alert", "openUrl"])]);
    assert!(rig.told().is_empty(), "nothing changed since the load");
}

#[test]
fn a_running_plugin_hears_each_change_and_the_same_set_again_is_silent() {
    let mut rig = Rig::new([]);
    rig.start(declaring(vec![ALERT, OPEN]));
    rig.regrant(vec![ALERT]);
    rig.regrant(vec![ALERT]);
    rig.regrant(vec![OPEN, ALERT]);
    rig.regrant(vec![ALERT, OPEN]);
    assert_eq!(
        rig.told(),
        [json!(["notch.alert"]), json!(["notch.alert", "openUrl"])],
        "two quick changes are two events, the last one current"
    );
}

#[test]
fn a_grant_the_manifest_does_not_declare_is_not_told() {
    let mut rig = Rig::new([]);
    rig.start(declaring(vec![ALERT]));
    rig.regrant(vec![OPEN]);
    assert!(rig.told().is_empty(), "{:?}", rig.told());
}

#[test]
fn a_plugin_not_running_hears_nothing_and_reads_its_grants_at_the_next_load() {
    let mut rig = Rig::new([]);
    rig.regrant(vec![ALERT]);
    rig.start(declaring(vec![ALERT]));
    rig.stop();
    rig.regrant(vec![]);
    assert!(rig.told().is_empty());
    rig.start(declaring(vec![ALERT]));
    assert_eq!(rig.granted_at_load(), [json!(["notch.alert"]), json!([])]);
}

/// Starts the plugin and runs its load, leaving it in `onLoad` with the answer not yet handled.
fn in_on_load(rig: &mut Rig) -> Vec<PluginEvent> {
    rig.life.start(declaring(vec![ALERT]), &*rig.timers);
    let loaded: Vec<_> = lock(&rig.posted).drain(..).collect();
    for event in loaded {
        rig.life.on_event(event, &rig.permissions, &*rig.timers);
    }
    lock(&rig.posted).drain(..).collect()
}

#[test]
fn a_change_during_on_load_is_told_once_it_finishes() {
    let mut rig = Rig::new([]);
    let on_load = in_on_load(&mut rig);
    rig.regrant(vec![ALERT]);
    assert!(rig.told().is_empty(), "onLoad still runs");
    for event in on_load {
        rig.life.on_event(event, &rig.permissions, &*rig.timers);
    }
    assert_eq!(rig.told(), [json!(["notch.alert"])]);
}

#[test]
fn a_change_undone_during_on_load_is_not_told() {
    let mut rig = Rig::new([]);
    let on_load = in_on_load(&mut rig);
    rig.regrant(vec![ALERT]);
    rig.regrant(vec![]);
    for event in on_load {
        rig.life.on_event(event, &rig.permissions, &*rig.timers);
    }
    assert!(rig.told().is_empty());
}
