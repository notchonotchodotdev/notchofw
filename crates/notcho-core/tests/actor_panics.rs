//! Panic containment at the actor boundary (spec §5.1, ADR 0006): a panic while handling a
//! message, a timer or an effect is caught, the host is told, and the core restarts as if fresh,
//! from persisted settings. At most 3 restarts a minute; the next crash stops the core.

use std::panic;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use notcho_core::actor::{Core, Input, Logic, Mailbox, Ports, Rejected};
use notcho_core::clock::VirtualClock;
use notcho_core::host::{HostCall, HostNotice, RecordingHost, Severity};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::settings::{MemorySettingsRepo, SettingsRepo};
use notcho_protocol::bridge::ColorScheme;
use notcho_protocol::event::{Appearance, HostEvent, Key, KeyEvent, Modifiers, SystemEvent};
use notcho_protocol::geometry::DisplayId;
use notcho_protocol::geometry::DisplayInfo;
use serde_json::json;

const WAIT: Duration = Duration::from_secs(5);

fn key(c: char) -> HostEvent {
    HostEvent::Key(KeyEvent {
        key: Key::Character(c),
        modifiers: Modifiers::default(),
    })
}

fn info(message: &str) -> HostCall {
    HostCall::Notify(HostNotice {
        severity: Severity::Info,
        plugin: None,
        message: message.to_owned(),
    })
}

fn displays(ids: &[&str]) -> HostEvent {
    let displays = ids.iter().map(|id| {
        serde_json::from_value::<DisplayInfo>(json!({
            "id": id, "bounds": { "x": 0, "y": 0, "width": 100, "height": 100 },
            "scale": 1, "menuBarHeight": 0, "isBuiltin": false,
        }))
        .unwrap()
    });
    HostEvent::DisplaysChanged(displays.collect())
}

fn appearance(reduce_motion: bool) -> HostEvent {
    HostEvent::AppearanceChanged(Appearance {
        reduce_motion,
        increase_contrast: false,
        locale: "en-CA".to_owned(),
        right_to_left: false,
        languages: Vec::new(),
        color_scheme: ColorScheme::Light,
    })
}

/// Reports displays (an empty list panics), appearances, focus and system events, and, for every key, the persisted launch count and how many keys this instance has seen.
/// `p` panics, `t` arms a 1 s timer that panics when it fires, `w` asks the host to write the
/// clipboard (the test host panics on it).
struct Keys {
    launches: u64,
    seen: u64,
    out: Sender<String>,
}

impl Logic for Keys {
    fn handle(&mut self, input: Input, timers: &dyn Scheduler) -> Vec<HostCall> {
        let held = match &input {
            Input::Host(HostEvent::DisplaysChanged(displays)) => {
                let first = displays.first().expect("boom in displays");
                Some(format!("displays {}", first.id().as_str()))
            }
            Input::Host(HostEvent::AppearanceChanged(a)) => {
                Some(format!("reduce motion {}", a.reduce_motion))
            }
            Input::Host(HostEvent::Focus(on)) => Some(format!("focus {on}")),
            Input::Host(HostEvent::System(SystemEvent::FullScreenChanged { display, on })) => {
                Some(format!("full screen {} {on}", display.as_str()))
            }
            Input::Host(HostEvent::System(event)) => Some(format!("{event:?}")),
            _ => None,
        };
        if let Some(held) = held {
            self.seen += 1;
            self.out
                .send(format!("{held}: seen={}", self.seen))
                .unwrap();
            return Vec::new();
        }
        let Input::Host(HostEvent::Key(KeyEvent {
            key: Key::Character(c),
            ..
        })) = input
        else {
            panic!("a timer fired: boom in timer");
        };
        self.seen += 1;
        match c {
            'p' => panic!("boom in handler"),
            't' => {
                timers.set_timeout(Duration::from_secs(1));
            }
            'w' => return vec![HostCall::WriteText("x".to_owned())],
            _ => {}
        }
        let line = format!("{c}: launches={} seen={}", self.launches, self.seen);
        self.out.send(line.clone()).unwrap();
        vec![info(&line)]
    }
}

struct Rig {
    core: Core<Keys>,
    host: Arc<RecordingHost>,
    out: Receiver<String>,
    clock: Arc<VirtualClock>,
    logger: Arc<CapturingLogger>,
    builds: Arc<Mutex<u32>>,
}

/// `fail_builds` makes that many builds of the logic panic, starting from the `from`th.
fn rig(fail_builds: std::ops::Range<u32>) -> Rig {
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let host = Arc::new(RecordingHost::replying(|call| {
        if *call == HostCall::WriteText("x".to_owned()) {
            panic!("boom in host port");
        }
    }));
    let settings = Arc::new(MemorySettingsRepo::default());
    let mut s = serde_json::Map::new();
    s.insert("launches".to_owned(), json!(7));
    settings.save(&s).unwrap();
    let (out_tx, out) = mpsc::channel();
    let logger = Arc::new(CapturingLogger::new(Level::Debug));
    let builds = Arc::new(Mutex::new(0));
    let counter = Arc::clone(&builds);
    let core = Core::start(
        move |_: &Mailbox| {
            let n = {
                let mut n = counter.lock().unwrap();
                *n += 1;
                *n
            };
            if fail_builds.contains(&n) {
                panic!("boom in build {n}");
            }
            let loaded = settings.load().unwrap().settings;
            Keys {
                launches: loaded["launches"].as_u64().unwrap(),
                seen: 0,
                out: out_tx.clone(),
            }
        },
        Ports::all(host.clone()),
        Arc::new(ClockScheduler::new(clock.clone())),
        clock.clone(),
        logger.clone(),
        64,
    );
    Rig {
        core,
        host,
        out,
        clock,
        logger,
        builds,
    }
}

fn line(out: &Receiver<String>) -> String {
    out.recv_timeout(WAIT).expect("the core answered")
}

fn errors(host: &RecordingHost) -> Vec<String> {
    host.calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::Notify(n) if n.severity == Severity::Error => Some(n.message),
            _ => None,
        })
        .collect()
}

fn stop<L>(core: &Core<L>) {
    core.shutdown();
    core.join();
}

#[test]
fn a_panic_while_handling_a_message_restarts_the_core_as_if_fresh() {
    let r = rig(0..0);
    for c in ['a', 'b', 'p', 'c'] {
        r.core.send(key(c)).unwrap();
    }
    assert_eq!(line(&r.out), "a: launches=7 seen=1");
    assert_eq!(line(&r.out), "b: launches=7 seen=2");
    assert_eq!(
        line(&r.out),
        "c: launches=7 seen=1",
        "a fresh logic, rebuilt from persisted settings"
    );
    stop(&r.core);

    assert_eq!(
        errors(&r.host),
        ["the core crashed and restarted: boom in handler"]
    );
    assert_eq!(*r.builds.lock().unwrap(), 2);
}

#[test]
fn a_panic_in_a_host_port_is_contained_too() {
    let r = rig(0..0);
    r.core.send(key('a')).unwrap();
    r.core.send(key('w')).unwrap();
    r.core.send(key('b')).unwrap();
    assert_eq!(line(&r.out), "a: launches=7 seen=1");
    assert_eq!(line(&r.out), "b: launches=7 seen=1");
    stop(&r.core);
    assert_eq!(
        errors(&r.host),
        ["the core crashed and restarted: boom in host port"]
    );
}

#[test]
fn a_panic_in_a_timer_restarts_the_core_and_the_old_timers_are_gone() {
    let r = rig(0..0);
    r.core.send(key('t')).unwrap();
    r.core.send(key('t')).unwrap();
    assert_eq!(line(&r.out), "t: launches=7 seen=1");
    assert_eq!(line(&r.out), "t: launches=7 seen=2");

    r.clock.advance(Duration::from_secs(1)); // both timers are due; the first one panics
    r.core.send(key('a')).unwrap();
    assert_eq!(line(&r.out), "a: launches=7 seen=1");
    stop(&r.core);
    assert_eq!(
        errors(&r.host),
        ["the core crashed and restarted: a timer fired: boom in timer"],
        "the second timer was cleared with the old logic"
    );
}

#[test]
fn the_panic_text_goes_to_the_core_log_with_its_location() {
    let r = rig(0..0);
    r.core.send(key('p')).unwrap();
    r.core.send(key('a')).unwrap();
    line(&r.out);
    stop(&r.core);
    let logged: Vec<_> = r
        .logger
        .records()
        .into_iter()
        .filter(|rec| rec.level == Level::Error)
        .map(|rec| rec.message)
        .collect();
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert!(
        logged[0].starts_with("core panicked at ")
            && logged[0].contains("actor_panics.rs")
            && logged[0].ends_with(": boom in handler"),
        "{}",
        logged[0]
    );
}

#[test]
fn panics_on_other_threads_keep_the_default_hook() {
    let r = rig(0..0);
    r.core.send(key('a')).unwrap();
    line(&r.out); // the hook is installed by now
    let elsewhere = thread::spawn(|| panic!("not the core")).join();
    assert!(elsewhere.is_err());
    stop(&r.core);
    assert!(
        r.logger
            .records()
            .iter()
            .all(|rec| !rec.message.contains("not the core")),
        "other threads' panics stay out of the core log"
    );
    let _ = panic::take_hook; // the hook chains to the previous one; nothing to restore
}

#[test]
fn a_fourth_crash_within_a_minute_stops_the_core_with_a_fatal_notice() {
    let r = rig(0..0);
    for _ in 0..4 {
        r.core.send(key('p')).unwrap();
    }
    r.core.join(); // the core stopped by itself
    assert_eq!(r.core.send(key('a')), Err(Rejected::ShutDown));
    assert_eq!(
        errors(&r.host),
        [
            "the core crashed and restarted: boom in handler",
            "the core crashed and restarted: boom in handler",
            "the core crashed and restarted: boom in handler",
            "the core crashed 4 times in a minute and stopped: boom in handler",
        ]
    );
}

#[test]
fn crashes_more_than_a_minute_apart_keep_restarting() {
    let r = rig(0..0);
    for n in 1..=6 {
        r.core.send(key('p')).unwrap();
        r.core.send(key('a')).unwrap();
        assert_eq!(line(&r.out), "a: launches=7 seen=1", "crash {n}");
        r.clock.advance(Duration::from_secs(61));
    }
    stop(&r.core);
    assert_eq!(errors(&r.host).len(), 6);
}

#[test]
fn a_restart_that_panics_counts_and_does_not_loop() {
    // Build 1 works; builds 2 onwards panic. One crash in a handler, then every rebuild fails.
    let r = rig(2..100);
    r.core.send(key('p')).unwrap();
    r.core.join();
    assert_eq!(
        errors(&r.host),
        [
            "the core crashed and restarted: boom in handler",
            "the core crashed and restarted: boom in build 2",
            "the core crashed and restarted: boom in build 3",
            "the core crashed 4 times in a minute and stopped: boom in build 4",
        ]
    );
    assert_eq!(*r.builds.lock().unwrap(), 4);
}

#[test]
fn a_first_build_that_panics_is_contained() {
    let r = rig(1..2);
    r.core.send(key('a')).unwrap();
    assert_eq!(line(&r.out), "a: launches=7 seen=1");
    stop(&r.core);
    assert_eq!(
        errors(&r.host),
        ["the core crashed and restarted: boom in build 1"]
    );
}

#[test]
fn a_panic_with_a_non_string_payload_is_reported_generically() {
    struct Odd;
    impl Logic for Odd {
        fn handle(&mut self, _: Input, _: &dyn Scheduler) -> Vec<HostCall> {
            panic::panic_any(42_u8)
        }
    }
    let host = Arc::new(RecordingHost::new());
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let core = Core::start(
        |_: &Mailbox| Odd,
        Ports::all(host.clone()),
        Arc::new(ClockScheduler::new(clock.clone())),
        clock,
        Arc::new(CapturingLogger::new(Level::Debug)),
        8,
    );
    core.send(key('a')).unwrap();
    stop(&core);
    assert_eq!(
        errors(&host),
        ["the core crashed and restarted: a panic without a message"]
    );
}

#[test]
fn a_final_crash_in_a_timer_drops_the_waiting_message() {
    let r = rig(0..0);
    for _ in 0..3 {
        r.core.send(key('p')).unwrap();
    }
    r.core.send(key('t')).unwrap();
    assert_eq!(line(&r.out), "t: launches=7 seen=1");
    r.clock.advance(Duration::from_secs(1));
    // The due timer crashes a 4th time and stops the core; this message either waits and is
    // dropped, or arrives after the stop and is refused. Both are right; which one is a race.
    let sent = r.core.send(key('a'));
    assert!(matches!(sent, Ok(()) | Err(Rejected::ShutDown)), "{sent:?}");
    r.core.join();
    assert!(
        r.out.try_recv().is_err(),
        "the stopped core never handled it"
    );
    assert_eq!(
        errors(&r.host).last().map(String::as_str),
        Some("the core crashed 4 times in a minute and stopped: a timer fired: boom in timer")
    );
}

#[test]
fn a_crash_exactly_a_minute_old_no_longer_counts() {
    let r = rig(0..0);
    for _ in 0..3 {
        r.core.send(key('p')).unwrap();
    }
    r.core.send(key('a')).unwrap();
    line(&r.out); // the three crashes at t = 0 are handled
    r.clock.advance(Duration::from_secs(60));
    r.core.send(key('p')).unwrap();
    r.core.send(key('b')).unwrap();
    assert_eq!(line(&r.out), "b: launches=7 seen=1", "still running");
    stop(&r.core);
    assert_eq!(errors(&r.host).len(), 4);
}

#[test]
fn work_queued_behind_a_crash_runs_on_the_rebuilt_logic() {
    let r = rig(0..0);
    r.core.send(key('a')).unwrap();
    r.core.send(key('p')).unwrap();
    r.core
        .run(|keys: &mut Keys, _: &dyn Scheduler| {
            keys.out.send(format!("work: seen={}", keys.seen)).unwrap();
            Vec::new()
        })
        .unwrap();
    assert_eq!(line(&r.out), "a: launches=7 seen=1");
    assert_eq!(line(&r.out), "work: seen=0", "a fresh logic");
    stop(&r.core);
}

#[test]
fn work_that_panics_is_a_crash_and_only_it_is_lost() {
    let r = rig(0..0);
    r.core
        .run(|_: &mut Keys, _: &dyn Scheduler| panic!("boom in work"))
        .unwrap();
    r.core.send(key('a')).unwrap();
    assert_eq!(line(&r.out), "a: launches=7 seen=1");
    stop(&r.core);
    assert_eq!(
        errors(&r.host),
        ["the core crashed and restarted: boom in work"]
    );
}

fn lines(out: &Receiver<String>, n: usize) -> Vec<String> {
    (0..n).map(|_| line(out)).collect()
}

#[test]
fn the_rebuilt_logic_gets_the_hosts_latest_appearance_and_displays_again() {
    let r = rig(0..0);
    r.core.send(displays(&["A"])).unwrap();
    r.core.send(appearance(true)).unwrap();
    r.core.send(displays(&["B"])).unwrap();
    for c in ['p', 'a'] {
        r.core.send(key(c)).unwrap();
    }
    assert_eq!(
        lines(&r.out, 6),
        [
            "displays A: seen=1",
            "reduce motion true: seen=2",
            "displays B: seen=3",
            // Rebuilt: the appearance first, so the notches are laid out with it.
            "reduce motion true: seen=1",
            "displays B: seen=2",
            "a: launches=7 seen=3",
        ]
    );
    stop(&r.core);
}

#[test]
fn displays_sent_during_the_rebuild_follow_the_replayed_ones() {
    let r = rig(0..0);
    r.core.send(displays(&["A"])).unwrap();
    r.core.send(key('p')).unwrap();
    r.core.send(displays(&["B"])).unwrap();
    assert_eq!(
        lines(&r.out, 3),
        [
            "displays A: seen=1",
            "displays A: seen=1",
            "displays B: seen=2"
        ]
    );
    stop(&r.core);
}

#[test]
fn displays_that_crash_the_logic_are_not_handed_to_the_rebuilt_one() {
    let r = rig(0..0);
    r.core.send(displays(&["A"])).unwrap();
    r.core.send(displays(&[])).unwrap();
    r.core.send(key('a')).unwrap();
    assert_eq!(
        lines(&r.out, 3),
        [
            "displays A: seen=1",
            "displays A: seen=1",
            "a: launches=7 seen=2"
        ]
    );
    stop(&r.core);
    assert_eq!(
        errors(&r.host),
        ["the core crashed and restarted: boom in displays"]
    );
}

fn full_screen(display: &str, on: bool) -> HostEvent {
    HostEvent::System(SystemEvent::FullScreenChanged {
        display: DisplayId::try_from(display.to_owned()).unwrap(),
        on,
    })
}

#[test]
fn the_rebuilt_logic_gets_the_latest_lock_sleep_focus_and_full_screen_again() {
    let r = rig(0..0);
    for event in [
        HostEvent::System(SystemEvent::DidWake),
        full_screen("A", true),
        HostEvent::Focus(true),
        HostEvent::System(SystemEvent::ScreenLocked),
        appearance(true),
        displays(&["A", "B"]),
        full_screen("B", true),
        HostEvent::System(SystemEvent::WillSleep),
        full_screen("A", false),
        HostEvent::Focus(false),
        HostEvent::System(SystemEvent::ClockChanged),
    ] {
        r.core.send(event).unwrap();
    }
    r.core.send(key('p')).unwrap();
    assert_eq!(
        lines(&r.out, 11)[10],
        "ClockChanged: seen=11",
        "the events before the crash"
    );
    assert_eq!(
        lines(&r.out, 7),
        [
            // Rebuilt: the appearance, the displays, then the rest, each the latest.
            "reduce motion true: seen=1",
            "displays A: seen=2",
            "ScreenLocked: seen=3",
            "WillSleep: seen=4",
            "focus false: seen=5",
            "full screen B true: seen=6",
            "full screen A false: seen=7",
        ]
    );
    stop(&r.core);
}

#[test]
fn a_display_gone_takes_its_full_screen_state_with_it() {
    let r = rig(0..0);
    r.core.send(displays(&["A", "B"])).unwrap();
    r.core.send(full_screen("A", true)).unwrap();
    r.core.send(full_screen("B", true)).unwrap();
    r.core.send(displays(&["B"])).unwrap();
    r.core.send(key('p')).unwrap();
    r.core.send(key('a')).unwrap();
    assert_eq!(
        lines(&r.out, 7)[4..],
        [
            "displays B: seen=1",
            "full screen B true: seen=2",
            "a: launches=7 seen=3",
        ]
    );
    stop(&r.core);
}
