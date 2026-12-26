//! The core actor (spec §5.1): one thread owns the logic; `Core` only enqueues. Messages run in
//! FIFO order, effects go to the host ports with no lock held, timers wake the actor on their own,
//! and shutdown drains the inbox.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime};

use notcho_core::actor::{Core, Input, Logic, Mailbox, Ports, Rejected};
use notcho_core::clock::{Clock, SystemClock, VirtualClock};
use notcho_core::host::{HostCall, HostNotice, RecordingHost, Severity, Url};
use notcho_core::lifecycle::{Job, PluginEvent, Sent};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::sandbox::{JobError, Outbound};
use notcho_core::scheduler::{ClockScheduler, Scheduler, TimerId};
use notcho_protocol::event::{
    HostEvent, Key, KeyEvent, Modifiers, PointerEvent, PointerKind, SystemEvent,
};
use notcho_protocol::geometry::{DisplayId, Point};
use serde_json::json;

const WAIT: Duration = Duration::from_secs(5);

fn key(n: u8) -> HostEvent {
    HostEvent::Key(KeyEvent {
        key: Key::Function(n),
        modifiers: Modifiers::default(),
    })
}

fn moved(display: &str, x: f64) -> HostEvent {
    HostEvent::Pointer(PointerEvent {
        display: DisplayId::new(display).unwrap(),
        kind: PointerKind::Move(Point::new(x, 1.0).unwrap()),
    })
}

fn notice(message: String) -> HostCall {
    HostCall::Notify(HostNotice {
        severity: Severity::Info,
        plugin: None,
        message,
    })
}

/// Test logic: reports every input, answers each host event with one notice, and arms or
/// cancels timers when told to by a `Function` key: F1 arms 10 ms, F2 arms and cancels 10 ms,
/// F3 waits for `gate` before returning.
struct Echo {
    seen: Sender<Input>,
    gate: Option<Receiver<()>>,
}

impl Logic for Echo {
    fn handle(&mut self, input: Input, timers: &dyn Scheduler) -> Vec<HostCall> {
        let effects = match &input {
            Input::Host(HostEvent::Key(KeyEvent {
                key: Key::Function(n),
                ..
            })) => {
                match n {
                    1 => {
                        timers.set_timeout(Duration::from_millis(10));
                    }
                    2 => timers.cancel(timers.set_timeout(Duration::from_millis(10))),
                    // Reported before blocking, so the test knows the actor is busy.
                    3 => {
                        self.seen.send(input.clone()).unwrap();
                        self.gate.as_ref().unwrap().recv().unwrap();
                        return vec![notice("F3".to_owned())];
                    }
                    _ => {}
                }
                vec![notice(format!("F{n}"))]
            }
            Input::Host(other) => vec![notice(format!("{other:?}"))],
            Input::Timer(_) | Input::Plugin(_) => vec![],
        };
        // Reported after any timer is armed, so the test can't move the clock first.
        self.seen.send(input).unwrap();
        effects
    }
}

struct Rig {
    core: Core<Echo>,
    host: Arc<RecordingHost>,
    seen: Receiver<Input>,
    clock: Arc<VirtualClock>,
}

fn rig_with(host: Arc<RecordingHost>, capacity: usize, gate: Option<Receiver<()>>) -> Rig {
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let (seen_tx, seen) = mpsc::channel();
    let timers = Arc::new(ClockScheduler::new(clock.clone()));
    let core = Core::start(
        once(Echo {
            seen: seen_tx,
            gate,
        }),
        Ports::all(host.clone()),
        timers,
        clock.clone(),
        Arc::new(CapturingLogger::new(Level::Debug)),
        capacity,
    );
    Rig {
        core,
        host,
        seen,
        clock,
    }
}

fn rig() -> Rig {
    rig_with(Arc::new(RecordingHost::new()), 64, None)
}

fn next(seen: &Receiver<Input>) -> Input {
    seen.recv_timeout(WAIT).expect("the actor handled an input")
}

fn stop<L>(core: &Core<L>) {
    core.shutdown();
    core.join();
}

#[test]
fn messages_are_handled_in_fifo_order_and_their_effects_reach_the_host_in_order() {
    let Rig {
        core, host, seen, ..
    } = rig();
    for n in 10..60 {
        core.send(key(n)).unwrap();
    }
    stop(&core);

    let order: Vec<Input> = seen.try_iter().collect();
    assert_eq!(
        order,
        (10..60).map(|n| Input::Host(key(n))).collect::<Vec<_>>()
    );
    assert_eq!(
        host.calls(),
        (10..60)
            .map(|n| notice(format!("F{n}")))
            .collect::<Vec<_>>()
    );
}

#[test]
fn sends_from_many_threads_are_all_handled() {
    let Rig { core, seen, .. } = rig_with(Arc::new(RecordingHost::new()), 1000, None);
    let senders: Vec<_> = (0..4)
        .map(|_| {
            let core = core.clone();
            thread::spawn(move || (10..110).for_each(|n| core.send(key(n)).unwrap()))
        })
        .collect();
    for sender in senders {
        sender.join().unwrap();
    }
    stop(&core);
    assert_eq!(seen.try_iter().count(), 400);
}

#[test]
fn a_host_callback_that_re_enters_the_core_does_not_deadlock() {
    // The host calls back into the core from inside a port call, while the actor is still
    // performing that effect.
    let slot: Arc<OnceLock<Core<Echo>>> = Arc::default();
    let hook_slot = Arc::clone(&slot);
    let host = Arc::new(RecordingHost::replying(move |call| {
        if *call == notice("F7".to_owned()) {
            hook_slot.get().unwrap().send(key(8)).unwrap();
        }
    }));
    let Rig { core, seen, .. } = rig_with(host, 64, None);
    slot.set(core.clone()).ok();

    core.send(key(7)).unwrap();
    assert_eq!(next(&seen), Input::Host(key(7)));
    assert_eq!(
        next(&seen),
        Input::Host(key(8)),
        "the re-entrant send is handled next"
    );
    stop(&core);
}

#[test]
fn shutdown_drains_the_inbox_then_stops() {
    let (open, gate) = mpsc::channel();
    let Rig { core, seen, .. } = rig_with(Arc::new(RecordingHost::new()), 64, Some(gate));
    core.send(key(3)).unwrap(); // blocks the actor until the gate opens
    for n in 20..30 {
        core.send(key(n)).unwrap();
    }
    core.shutdown();
    open.send(()).unwrap();
    core.join();

    let handled: Vec<Input> = seen.try_iter().collect();
    assert_eq!(handled.len(), 11, "everything queued before shutdown ran");
    assert_eq!(handled.last(), Some(&Input::Host(key(29))));
}

#[test]
fn a_message_after_shutdown_is_ignored() {
    let Rig { core, seen, .. } = rig();
    stop(&core);
    assert_eq!(core.send(key(1)), Err(Rejected::ShutDown));
    core.shutdown();
    core.join();
    assert!(seen.try_iter().next().is_none());
}

#[test]
fn the_inbox_is_bounded_and_pointer_moves_coalesce() {
    let (open, gate) = mpsc::channel();
    let Rig { core, seen, .. } = rig_with(Arc::new(RecordingHost::new()), 3, Some(gate));
    core.send(key(3)).unwrap();
    assert_eq!(next(&seen), Input::Host(key(3)), "the actor is now blocked");

    core.send(moved("a", 1.0)).unwrap();
    core.send(moved("a", 2.0)).unwrap(); // replaces the queued move on the same display
    core.send(moved("b", 3.0)).unwrap(); // another display: queued
    core.send(key(40)).unwrap();
    assert_eq!(core.send(key(41)), Err(Rejected::Full));
    assert_eq!(
        core.send(moved("b", 4.0)),
        Err(Rejected::Full),
        "a move behind another event doesn't coalesce"
    );

    open.send(()).unwrap();
    stop(&core);
    assert_eq!(
        seen.try_iter().collect::<Vec<_>>(),
        vec![
            Input::Host(moved("a", 2.0)),
            Input::Host(moved("b", 3.0)),
            Input::Host(key(40)),
        ]
    );
}

#[test]
fn a_move_coalesces_into_the_tail_even_when_the_inbox_is_full() {
    let (open, gate) = mpsc::channel();
    let Rig { core, seen, .. } = rig_with(Arc::new(RecordingHost::new()), 2, Some(gate));
    core.send(key(3)).unwrap();
    next(&seen);
    core.send(key(50)).unwrap();
    core.send(moved("a", 1.0)).unwrap();
    core.send(moved("a", 9.0)).unwrap();
    open.send(()).unwrap();
    stop(&core);
    assert_eq!(
        seen.try_iter().collect::<Vec<_>>(),
        vec![Input::Host(key(50)), Input::Host(moved("a", 9.0))]
    );
}

#[test]
fn a_timer_that_fell_due_during_sleep_fires_on_wake_before_the_wake_event() {
    let Rig {
        core, seen, clock, ..
    } = rig();
    core.send(key(1)).unwrap(); // arms a 10 ms timer
    assert_eq!(next(&seen), Input::Host(key(1)));

    clock.advance(Duration::from_secs(3600)); // the Mac slept; nothing woke the actor
    let wake = HostEvent::System(SystemEvent::DidWake);
    core.send(wake.clone()).unwrap();
    assert!(
        matches!(next(&seen), Input::Timer(_)),
        "the overdue timer first"
    );
    assert_eq!(next(&seen), Input::Host(wake));
    stop(&core);
}

#[test]
fn a_cancelled_timer_never_fires() {
    let Rig {
        core, seen, clock, ..
    } = rig();
    core.send(key(2)).unwrap();
    next(&seen);
    clock.advance(Duration::from_secs(1));
    core.send(key(9)).unwrap();
    assert_eq!(next(&seen), Input::Host(key(9)));
    stop(&core);
}

/// Real clock: arms a timer on the first event and reports when it fires.
struct Alarm {
    fired: Sender<TimerId>,
    delay: Duration,
}

impl Logic for Alarm {
    fn handle(&mut self, input: Input, timers: &dyn Scheduler) -> Vec<HostCall> {
        match input {
            Input::Host(_) | Input::Plugin(_) => {
                timers.set_timeout(self.delay);
            }
            Input::Timer(id) => self.fired.send(id).unwrap(),
        }
        vec![]
    }
}

/// A clock that counts how often the actor reads it.
struct Counting(VirtualClock, AtomicUsize);

impl Clock for Counting {
    fn monotonic(&self) -> Duration {
        self.1.fetch_add(1, Ordering::Relaxed);
        self.0.monotonic()
    }

    fn wall(&self) -> SystemTime {
        self.0.wall()
    }
}

#[test]
fn a_pending_timer_puts_the_actor_to_sleep_rather_than_spinning() {
    let clock = Arc::new(Counting(
        VirtualClock::new(SystemTime::UNIX_EPOCH),
        AtomicUsize::new(0),
    ));
    let (seen_tx, seen) = mpsc::channel();
    let core = Core::start(
        once(Echo {
            seen: seen_tx,
            gate: None,
        }),
        Ports::all(Arc::new(RecordingHost::new())),
        Arc::new(ClockScheduler::new(clock.clone())),
        clock.clone(),
        Arc::new(CapturingLogger::new(Level::Debug)),
        8,
    );
    core.send(key(1)).unwrap();
    next(&seen);
    let before = clock.1.load(Ordering::Relaxed);
    // The virtual clock stands still, so the 10 ms timer stays pending: the actor wakes about
    // every 10 ms of real time to look again, never in a busy loop.
    thread::sleep(Duration::from_millis(100));
    let reads = clock.1.load(Ordering::Relaxed) - before;
    assert!(
        reads < 200,
        "the actor read the clock {reads} times in 100 ms"
    );
    stop(&core);
}

#[test]
fn on_the_real_clock_a_timer_wakes_the_actor_by_itself() {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let (fired, on_fire) = mpsc::channel();
    let core = Core::start(
        once(Alarm {
            fired,
            delay: Duration::from_millis(30),
        }),
        Ports::all(Arc::new(RecordingHost::new())),
        Arc::new(ClockScheduler::new(clock.clone())),
        clock.clone(),
        Arc::new(CapturingLogger::new(Level::Debug)),
        8,
    );
    let started = clock.monotonic();
    core.send(key(0)).unwrap();
    on_fire
        .recv_timeout(WAIT)
        .expect("the timer fired without another message");
    let took = clock.monotonic() - started;
    assert!(took >= Duration::from_millis(30), "not early: {took:?}");
    stop(&core);
}

/// Answers any input with one call to every host port method.
struct EveryPort;

fn every_call() -> Vec<HostCall> {
    use notcho_core::host::HostCall::*;
    use notcho_protocol::event::RequestId;
    use notcho_protocol::frame::{Animation, RenderFrame, Seq, StateFrame};
    use notcho_protocol::geometry::Rect;
    use notcho_protocol::permission::{Permission, PermissionRequest};
    use notcho_protocol::state::NotchState;
    vec![
        ApplyState(StateFrame {
            seq: Seq::new(1),
            state: NotchState::Idle,
            display: DisplayId::new("a").unwrap(),
            frame: Rect::new(0.0, 0.0, 10.0, 10.0).unwrap(),
            animation: Animation::None,
            appearance: notcho_protocol::bridge::NotchAppearance::default(),
            visible: Default::default(),
        }),
        Render(RenderFrame {
            seq: Seq::new(2),
            plugin: "p".to_owned(),
            revision: 0,
            slots: Default::default(),
        }),
        Image {
            plugin: "p".to_owned(),
            src: "https://img.example.com/a.png".to_owned(),
            image: notcho_core::network::Image {
                width: 1,
                height: 1,
                rgba: vec![255; 4].into(),
            },
        },
        ForgetImages("p".to_owned()),
        Exchange(notcho_protocol::wire::NetworkExchange {
            plugin: "p".to_owned(),
            method: "GET".to_owned(),
            url: "https://a.example/".to_owned(),
            status: None,
            error: Some("blocked".to_owned()),
            ms: 0,
        }),
        Arbitration(notcho_protocol::wire::Arbitration { plugins: vec![] }),
        ReadText(RequestId(1)),
        WriteText("t".to_owned()),
        Open(Url::parse("https://notchonotcho.dev").unwrap()),
        Prompt(PermissionRequest {
            id: RequestId(2),
            plugin: "p".to_owned(),
            name: "P".to_owned(),
            author: None,
            version: "1.0.0".to_owned(),
            permissions: vec![Permission::OpenUrl],
            replaces: None,
            preselected: vec![],
            signer: None,
        }),
        Dismiss(RequestId(2)),
        notice("n".to_owned()),
    ]
}

impl Logic for EveryPort {
    fn handle(&mut self, _: Input, _: &dyn Scheduler) -> Vec<HostCall> {
        every_call()
    }
}

#[test]
fn each_effect_goes_to_its_port() {
    let host = Arc::new(RecordingHost::new());
    let clock: Arc<dyn Clock> = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let core = Core::start(
        once(EveryPort),
        Ports::all(host.clone()),
        Arc::new(ClockScheduler::new(clock.clone())),
        clock,
        Arc::new(CapturingLogger::new(Level::Debug)),
        8,
    );
    core.send(key(0)).unwrap();
    stop(&core);
    assert_eq!(host.calls(), every_call());
}

/// Hands out `logic` once; these tests never crash, so the core never builds it again.
fn once<L>(logic: L) -> impl FnMut(&Mailbox) -> L + Send + 'static
where
    L: Send + 'static,
{
    let mut logic = Some(logic);
    move |_: &Mailbox| logic.take().expect("built once")
}

fn loaded(plugin: &str) -> PluginEvent {
    PluginEvent {
        plugin: plugin.to_owned(),
        generation: 1,
        sent: Sent::Loaded(Ok(())),
    }
}

#[test]
fn a_plugin_event_posted_from_a_sandbox_thread_arrives_as_an_input() {
    let (seen_tx, seen) = mpsc::channel();
    let mailbox = Arc::new(OnceLock::new());
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let core = Core::start(
        {
            let mailbox = mailbox.clone();
            move |posts: &Mailbox| {
                mailbox.get_or_init(|| posts.clone());
                Echo {
                    seen: seen_tx.clone(),
                    gate: None,
                }
            }
        },
        Ports::all(Arc::new(RecordingHost::new())),
        Arc::new(ClockScheduler::new(clock.clone())),
        clock,
        Arc::new(CapturingLogger::new(Level::Debug)),
        8,
    );
    core.send(key(9)).unwrap();
    next(&seen); // the logic is built, so the mailbox is known
    let posts: Mailbox = mailbox.get().unwrap().clone();
    thread::spawn({
        let posts = posts.clone();
        move || posts.post(loaded("a"))
    })
    .join()
    .unwrap();
    assert_eq!(next(&seen), Input::Plugin(loaded("a")));

    stop(&core);
    posts.post(loaded("late")); // shut down: refused quietly
    drop(core);
    posts.post(loaded("later")); // gone: ignored
    assert!(seen.try_recv().is_err());
}

// ---- Plugins' share of the inbox (spec §5.1) ------------------------------------------------------

/// A core of `capacity` whose actor is blocked in an F3 until `open` sends, and its mailbox.
fn blocked_with_mailbox(capacity: usize) -> (Core<Echo>, Mailbox, Receiver<Input>, Sender<()>) {
    let (seen_tx, seen) = mpsc::channel();
    let (open, gate) = mpsc::channel();
    let mailbox = Arc::new(OnceLock::new());
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let core = Core::start(
        {
            let mailbox = mailbox.clone();
            let mut gate = Some(gate);
            move |posts: &Mailbox| {
                mailbox.get_or_init(|| posts.clone());
                Echo {
                    seen: seen_tx.clone(),
                    gate: gate.take(),
                }
            }
        },
        Ports::all(Arc::new(RecordingHost::new())),
        Arc::new(ClockScheduler::new(clock.clone())),
        clock,
        Arc::new(CapturingLogger::new(Level::Debug)),
        capacity,
    );
    core.send(key(3)).unwrap();
    assert_eq!(next(&seen), Input::Host(key(3)), "the actor is now blocked");
    let posts = mailbox.get().unwrap().clone();
    (core, posts, seen, open)
}

fn event(plugin: &str, generation: u32, sent: Sent) -> PluginEvent {
    PluginEvent {
        plugin: plugin.to_owned(),
        generation,
        sent,
    }
}

fn render(plugin: &str, generation: u32, frame: serde_json::Value) -> PluginEvent {
    event(plugin, generation, Sent::Outbound(Outbound::render(frame)))
}

fn threw(plugin: &str, n: usize) -> PluginEvent {
    let error = JobError::Threw(format!("Error: {n}"));
    event(plugin, 1, Sent::Outbound(Outbound::Failed(error)))
}

/// Unblocks the actor, stops the core and returns what it handled after the F3.
fn handled(core: &Core<Echo>, seen: &Receiver<Input>, open: &Sender<()>) -> Vec<Input> {
    open.send(()).unwrap();
    stop(core);
    seen.try_iter().collect()
}

#[test]
fn a_plugins_queued_renders_merge_newest_slots_first() {
    let (core, posts, seen, open) = blocked_with_mailbox(4);
    posts.post(loaded("a"));
    posts.post(render(
        "a",
        1,
        json!({ "revision": 1, "slots": { "x": 1, "y": 1 } }),
    ));
    posts.post(render(
        "a",
        1,
        json!({ "revision": 2, "slots": { "y": 2, "z": null } }),
    ));
    posts.post(render(
        "a",
        2,
        json!({ "revision": 1, "slots": { "x": 3 } }),
    ));
    posts.post(render(
        "b",
        1,
        json!({ "revision": 7, "slots": { "x": 4 } }),
    ));
    posts.post(render(
        "a",
        1,
        json!({ "revision": 3, "slots": { "x": 5 } }),
    ));
    assert_eq!(
        handled(&core, &seen, &open),
        [
            loaded("a"),
            event(
                "a",
                1,
                Sent::Outbound(Outbound::Render {
                    frame: json!({ "revision": 3, "slots": { "x": 5, "y": 2, "z": null } }),
                    // Merged unmeasured: the sum of the three frames' lengths bounds it.
                    bytes: 105,
                })
            ),
            render("a", 2, json!({ "revision": 1, "slots": { "x": 3 } })),
            render("b", 1, json!({ "revision": 7, "slots": { "x": 4 } })),
        ]
        .map(Input::Plugin)
    );
}

#[test]
fn a_render_that_cannot_merge_replaces_the_queued_one() {
    let (core, posts, seen, open) = blocked_with_mailbox(4);
    posts.post(render(
        "a",
        1,
        json!({ "revision": 1, "slots": { "x": 1 } }),
    ));
    posts.post(render("a", 1, json!(42)));
    posts.post(render("b", 1, json!({ "revision": 1, "slots": [] })));
    posts.post(render(
        "b",
        1,
        json!({ "revision": 2, "slots": { "x": 1 } }),
    ));
    assert_eq!(
        handled(&core, &seen, &open),
        [
            render("a", 1, json!(42)),
            render("b", 1, json!({ "revision": 2, "slots": { "x": 1 } })),
        ]
        .map(Input::Plugin)
    );
}

#[test]
fn past_16_queued_errors_a_plugins_throws_are_dropped_but_not_its_strikes_or_crashes() {
    let (core, posts, seen, open) = blocked_with_mailbox(4);
    for n in 0..20 {
        posts.post(threw("a", n));
    }
    let failed = |error| event("a", 1, Sent::Outbound(Outbound::Failed(error)));
    posts.post(failed(JobError::Interrupted));
    posts.post(failed(JobError::OutOfMemory));
    posts.post(threw("b", 0));
    let mut want: Vec<_> = (0..16).map(|n| threw("a", n)).collect();
    want.extend([
        failed(JobError::Interrupted),
        failed(JobError::OutOfMemory),
        threw("b", 0),
    ]);
    assert_eq!(
        handled(&core, &seen, &open),
        want.into_iter().map(Input::Plugin).collect::<Vec<_>>()
    );
}

#[test]
fn plugin_events_never_crowd_out_host_events_and_answers_are_never_dropped() {
    let (core, posts, seen, open) = blocked_with_mailbox(1);
    let answered = |n: u64| event("a", 1, Sent::Answered(Job::Dispatch, Ok(json!(n))));
    for n in 0..10 {
        posts.post(answered(n));
    }
    core.send(key(40)).unwrap();
    assert_eq!(core.send(key(41)), Err(Rejected::Full));
    for n in 10..12 {
        posts.post(answered(n));
    }
    let mut want: Vec<_> = (0..10).map(|n| Input::Plugin(answered(n))).collect();
    want.push(Input::Host(key(40)));
    want.extend((10..12).map(|n| Input::Plugin(answered(n))));
    assert_eq!(handled(&core, &seen, &open), want);
}

#[test]
fn a_move_coalesces_into_the_last_host_event_behind_plugin_events() {
    let (core, posts, seen, open) = blocked_with_mailbox(1);
    core.send(moved("a", 1.0)).unwrap();
    posts.post(loaded("a"));
    core.send(moved("a", 2.0)).unwrap();
    assert_eq!(core.send(moved("b", 3.0)), Err(Rejected::Full));
    assert_eq!(
        handled(&core, &seen, &open),
        [Input::Host(moved("a", 2.0)), Input::Plugin(loaded("a"))]
    );
}

/// Work for [`Core::run`] that reports itself as a key, then answers with one notice.
fn job(n: u8) -> impl FnOnce(&mut Echo, &dyn Scheduler) -> Vec<HostCall> + Send + 'static {
    move |echo, _| {
        echo.seen.send(Input::Host(key(n))).unwrap();
        vec![notice(format!("job {n}"))]
    }
}

#[test]
fn work_runs_on_the_logic_in_turn_and_its_host_calls_reach_the_host() {
    let Rig {
        core, host, seen, ..
    } = rig();
    core.send(key(10)).unwrap();
    core.run(job(70)).unwrap();
    core.send(key(11)).unwrap();
    stop(&core);
    assert_eq!(
        seen.try_iter().collect::<Vec<_>>(),
        [key(10), key(70), key(11)].map(Input::Host)
    );
    assert_eq!(
        host.calls(),
        [
            notice("F10".to_owned()),
            notice("job 70".to_owned()),
            notice("F11".to_owned())
        ]
    );
}

#[test]
fn work_arms_timers_on_the_actors_scheduler() {
    let Rig {
        core, seen, clock, ..
    } = rig();
    core.run(|echo: &mut Echo, timers: &dyn Scheduler| {
        timers.set_timeout(Duration::from_millis(10));
        echo.seen.send(Input::Host(key(70))).unwrap();
        Vec::new()
    })
    .unwrap();
    assert_eq!(next(&seen), Input::Host(key(70)));
    clock.advance(Duration::from_millis(10));
    core.send(key(9)).unwrap();
    assert!(
        matches!(next(&seen), Input::Timer(_)),
        "the work's timer fired"
    );
    stop(&core);
}

#[test]
fn work_is_never_refused_for_a_full_inbox() {
    let (open, gate) = mpsc::channel();
    let Rig { core, seen, .. } = rig_with(Arc::new(RecordingHost::new()), 1, Some(gate));
    core.send(key(3)).unwrap();
    next(&seen);
    core.send(key(40)).unwrap();
    assert_eq!(core.send(key(41)), Err(Rejected::Full));
    core.run(job(70)).unwrap();
    core.run(job(71)).unwrap();
    open.send(()).unwrap();
    stop(&core);
    assert_eq!(
        seen.try_iter().collect::<Vec<_>>(),
        [key(40), key(70), key(71)].map(Input::Host)
    );
}

#[test]
fn work_after_shutdown_is_refused_and_never_runs() {
    let Rig { core, seen, .. } = rig();
    stop(&core);
    assert_eq!(core.run(job(70)).err(), Some(Rejected::ShutDown));
    assert!(seen.try_iter().next().is_none());
}

#[test]
fn work_posted_through_the_mailbox_runs_on_the_logic_until_the_core_is_gone() {
    let (seen_tx, seen) = mpsc::channel();
    let mailbox = Arc::new(OnceLock::new());
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let host = Arc::new(RecordingHost::new());
    let core = Core::start(
        {
            let mailbox = mailbox.clone();
            move |posts: &Mailbox| {
                mailbox.get_or_init(|| posts.clone());
                Echo {
                    seen: seen_tx.clone(),
                    gate: None,
                }
            }
        },
        Ports::all(host.clone()),
        Arc::new(ClockScheduler::new(clock.clone())),
        clock,
        Arc::new(CapturingLogger::new(Level::Debug)),
        8,
    );
    core.send(key(9)).unwrap();
    next(&seen);
    let posts: Mailbox = mailbox.get().unwrap().clone();
    thread::spawn({
        let posts = posts.clone();
        move || posts.run(job(70))
    })
    .join()
    .unwrap();
    assert_eq!(next(&seen), Input::Host(key(70)));
    stop(&core);
    assert!(host.calls().contains(&notice("job 70".to_owned())));
    drop(core);
    posts.run(job(71)); // gone: ignored
    assert!(seen.try_recv().is_err());
}
