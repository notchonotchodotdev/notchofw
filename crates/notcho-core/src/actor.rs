//! The core actor (spec §5.1) and composition root. One thread owns the [`Logic`] and handles one
//! input at a time: host events from the inbox, in FIFO order, and timers as they fall due. The
//! logic answers with host calls, which the actor performs with no lock held, so a host may call
//! back into [`Core`] from inside a port call. Every `Core` method only enqueues. Hosts run their
//! own commands (an install, a grant, a side-load, …) on the logic with [`Core::run`].
//!
//! The actor waits on a condition variable until the next deadline in [`Clock`] time or a new
//! message, whichever is first, and recomputes the wait after every pass (ADR 0004). It waits in
//! steps, so a timer the OS fires late can't carry a deadline past its time. After a
//! sleep, the host's did-wake event wakes it, and overdue timers fire before that event.
//!
//! A panic while handling an input or performing its effects is caught (ADR 0006). The host gets
//! an error notice, every timer is cleared, and the logic is built again from scratch, as on a
//! fresh start, then handed the host's latest appearance, displays, lock, sleep, focus and
//! per-display full screen again, which hosts send only when they change. A fourth crash within a
//! minute stops the core instead. On the actor thread, the panic hook writes panics to the core
//! log rather than stderr.

use std::any::Any;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::marker::PhantomData;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, Once, PoisonError, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use notcho_protocol::event::{HostEvent, SystemEvent};
use notcho_protocol::geometry::DisplayId;

use crate::clock::Clock;
use crate::host::{
    ClipboardPort, HostCall, HostNotice, Notifier, PermissionPrompter, Presenter, Severity,
    UrlOpener,
};
use crate::inbox::{Inbox, Message};
use crate::l10n;
use crate::lifecycle::PluginEvent;
use crate::log::{Level, Logger, Record};
use crate::resolution::{Resolution, System};
use crate::scheduler::{Scheduler, TimerId};

/// What the logic is asked to handle.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Host(HostEvent),
    Timer(TimerId),
    Plugin(PluginEvent),
}

/// The core's decisions (state machine, presentation, …), run on the actor thread only.
pub trait Logic: Send + 'static {
    /// Handles one input and returns the host calls to make, in order. Timers are armed and
    /// cancelled through `timers`.
    fn handle(&mut self, input: Input, timers: &dyn Scheduler) -> Vec<HostCall>;
}

/// The host ports the actor performs effects on.
#[derive(Clone)]
pub struct Ports {
    pub presenter: Arc<dyn Presenter>,
    pub clipboard: Arc<dyn ClipboardPort>,
    pub urls: Arc<dyn UrlOpener>,
    pub prompter: Arc<dyn PermissionPrompter>,
    pub notifier: Arc<dyn Notifier>,
}

impl Ports {
    /// Every port served by one host.
    pub fn all<H>(host: Arc<H>) -> Self
    where
        H: Presenter + ClipboardPort + UrlOpener + PermissionPrompter + Notifier + 'static,
    {
        Self {
            presenter: host.clone(),
            clipboard: host.clone(),
            urls: host.clone(),
            prompter: host.clone(),
            notifier: host,
        }
    }

    fn perform(&self, calls: Vec<HostCall>) {
        for call in calls {
            match call {
                HostCall::ApplyState(frame) => self.presenter.apply_state(frame),
                HostCall::Render(frame) => self.presenter.render(frame),
                HostCall::Image { plugin, src, image } => self.presenter.image(plugin, src, image),
                HostCall::ForgetImages(plugin) => self.presenter.forget_images(plugin),
                HostCall::Exchange(exchange) => self.presenter.exchange(exchange),
                HostCall::Arbitration(arbitration) => self.presenter.arbitration(arbitration),
                HostCall::ReadText(id) => self.clipboard.read_text(id),
                HostCall::WriteText(text) => self.clipboard.write_text(text),
                HostCall::Open(url) => self.urls.open(url),
                HostCall::Prompt(request) => self.prompter.prompt(request),
                HostCall::Dismiss(id) => self.prompter.dismiss(id),
                HostCall::Notify(notice) => self.notifier.notify(notice),
            }
        }
    }
}

/// Why [`Core::send`] refused a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    /// The inbox holds as many host events as its capacity; the message was dropped.
    Full,
    /// The core has shut down; the message was ignored.
    ShutDown,
}

struct Shared {
    inbox: Inbox,
    actor: Mutex<Option<JoinHandle<()>>>,
}

/// Where plugin sandboxes post what they send, from their own threads, into the actor's inbox.
/// The logic gets it when it is built. Posting to a core that has stopped does nothing.
#[derive(Clone)]
pub struct Mailbox(Weak<Shared>);

impl Mailbox {
    pub fn post(&self, event: PluginEvent) {
        if let Some(shared) = self.0.upgrade() {
            // Plugin events are bounded per plugin, never by the host's capacity (inbox.rs).
            _ = shared.inbox.send(Message::Plugin(event));
        }
    }

    /// Queues `work` on the logic, an `L`, as [`Core::run`] does: for what the core itself awaits
    /// off the actor, such as an update check's answer.
    pub fn run<L: Logic>(
        &self,
        work: impl FnOnce(&mut L, &dyn Scheduler) -> Vec<HostCall> + Send + 'static,
    ) {
        if let Some(shared) = self.0.upgrade() {
            _ = shared.inbox.send(Message::Run(Job::on(work)));
        }
    }
}

/// Work a host runs on the logic; see [`Core::run`]. The inbox isn't generic, so it takes the
/// logic as `Any`.
pub(crate) struct Job(Box<Work>);

impl Job {
    fn on<L: Logic>(
        work: impl FnOnce(&mut L, &dyn Scheduler) -> Vec<HostCall> + Send + 'static,
    ) -> Self {
        Self(Box::new(move |logic, timers| {
            let logic = logic
                .downcast_mut()
                .expect("a core's logic is the type it started with");
            work(logic, timers)
        }))
    }
}

type Work = dyn FnOnce(&mut dyn Any, &dyn Scheduler) -> Vec<HostCall> + Send;

/// A handle to the running core, whose logic is an `L`; clones share it.
pub struct Core<L>(Arc<Shared>, PhantomData<fn(L)>);

impl<L> Clone for Core<L> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0), PhantomData)
    }
}

impl<L: Logic> Core<L> {
    /// Starts the actor thread. `make` builds the logic from persisted state, given the mailbox
    /// its sandboxes post to; it runs on the actor thread at start and again after every crash. `clock` must be the clock `timers` keeps its
    /// deadlines in. `capacity` bounds the host events queued; plugins' events have their own bounds,
    /// and host commands have none.
    pub fn start(
        make: impl FnMut(&Mailbox) -> L + Send + 'static,
        ports: Ports,
        timers: Arc<dyn Scheduler>,
        clock: Arc<dyn Clock>,
        logger: Arc<dyn Logger>,
        capacity: usize,
    ) -> Self {
        let shared = Arc::new(Shared {
            inbox: Inbox::new(capacity),
            actor: Mutex::default(),
        });
        let actor = thread::Builder::new()
            .name("notcho-core".to_owned())
            .spawn({
                let shared = Arc::clone(&shared);
                move || run(&shared, make, &ports, &*timers, &*clock, logger)
            })
            .expect("the OS starts the core thread");
        *shared.actor.lock().unwrap_or_else(PoisonError::into_inner) = Some(actor);
        Self(shared, PhantomData)
    }

    /// Queues `work`, a host's command, to run on the logic in turn with the host events, and
    /// returns at once; the host calls it returns are made as an event's are. Commands are few,
    /// so the inbox's bound never refuses one; only a core that has shut down does. A crash before
    /// it runs leaves it to the rebuilt logic; a crash in it loses it, as any input.
    pub fn run(
        &self,
        work: impl FnOnce(&mut L, &dyn Scheduler) -> Vec<HostCall> + Send + 'static,
    ) -> Result<(), Rejected> {
        self.0.inbox.send(Message::Run(Job::on(work)))
    }
}

impl<L> Core<L> {
    /// Queues `event` and returns at once. A pointer move replaces a move for the same display
    /// at the back of the inbox, so moves never fill it.
    pub fn send(&self, event: HostEvent) -> Result<(), Rejected> {
        self.0.inbox.send(Message::Host(event))
    }

    /// Stops taking messages; the actor handles what is queued, then stops. Returns at once.
    pub fn shutdown(&self) {
        self.0.inbox.close();
    }

    /// Waits for the actor to stop. Don't call it from a host callback: that runs on the actor.
    pub fn join(&self) {
        let actor = self
            .0
            .actor
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(actor) = actor {
            actor.join().expect("the core thread doesn't panic");
        }
    }
}

/// Crashes allowed within [`CRASH_WINDOW`] that still restart the core; one more stops it.
const MAX_RESTARTS: usize = 3;
const CRASH_WINDOW: Duration = Duration::from_secs(60);

fn run<L: Logic>(
    shared: &Arc<Shared>,
    mut make: impl FnMut(&Mailbox) -> L,
    ports: &Ports,
    timers: &dyn Scheduler,
    clock: &dyn Clock,
    logger: Arc<dyn Logger>,
) {
    PANIC_LOG.with(|slot| *slot.borrow_mut() = Some(logger));
    install_panic_hook();
    let mut core = Supervisor {
        shared,
        ports,
        timers,
        clock,
        make: {
            let mailbox = Mailbox(Arc::downgrade(shared));
            move || make(&mailbox)
        },
        logic: None,
        crashes: VecDeque::new(),
        held: Held::default(),
    };
    let resolution = Resolution::new(System);
    loop {
        let (message, stopping) = shared.inbox.next(|| {
            let left = timers
                .next_deadline()
                .map(|at| at.saturating_sub(clock.monotonic()));
            resolution.before_wait(left);
            left.map(wait_step)
        });
        // Each input is guarded on its own, so a crash loses only the input that caused it.
        let running = core.guarded(|logic, _| {
            timers.fire_due(&mut |id| ports.perform(logic.handle(Input::Timer(id), timers)));
        }) && message.is_none_or(|message| {
            core.guarded(|logic, held| {
                ports.perform(match message {
                    Message::Host(event) => {
                        let kept = held_slot(&event).map(|slot| (slot, event.clone()));
                        let calls = logic.handle(Input::Host(event), timers);
                        // Kept once the logic took it without a panic, so a rebuild can't crash
                        // on it again.
                        if let Some((slot, event)) = kept {
                            held.keep(slot, event);
                        }
                        calls
                    }
                    Message::Plugin(event) => logic.handle(Input::Plugin(event), timers),
                    Message::Run(Job(work)) => work(logic, timers),
                });
            })
        });
        if !running || stopping {
            return;
        }
    }
}

/// Below this much time left, the actor waits for all of it.
const FINAL_WAIT: Duration = Duration::from_millis(1);

/// How long to wait with `left` until the next deadline. The OS may fire a wait late by a share
/// of its length (macOS coalesces timers by up to half the wait), so the actor waits two thirds
/// of what is left and waits again, and only waits out the last [`FINAL_WAIT`] whole: deadlines,
/// such as a frame's slot of the 60 a second (§10.2), are met within half a millisecond.
fn wait_step(left: Duration) -> Duration {
    if left <= FINAL_WAIT {
        left
    } else {
        left * 2 / 3
    }
}

/// Owns the logic on the actor thread and rebuilds it after a crash.
struct Supervisor<'a, L, F> {
    shared: &'a Shared,
    ports: &'a Ports,
    timers: &'a dyn Scheduler,
    clock: &'a dyn Clock,
    make: F,
    logic: Option<L>,
    crashes: VecDeque<Duration>,
    held: Held,
}

/// The host's latest state events, for a rebuilt logic: those hosts send only when they change.
#[derive(Default)]
struct Held {
    appearance: Option<HostEvent>,
    displays: Option<HostEvent>,
    lock: Option<HostEvent>,
    sleep: Option<HostEvent>,
    focus: Option<HostEvent>,
    /// The latest per display still connected, oldest change first.
    full_screen: Vec<(DisplayId, HostEvent)>,
}

/// Which of [`Held`]'s places an event goes in.
enum Slot {
    Appearance,
    /// The displays now connected.
    Displays(Vec<DisplayId>),
    Lock,
    Sleep,
    Focus,
    FullScreen(DisplayId),
}

/// Where [`Supervisor::held`] keeps `event`, if it is state hosts send only when it changes.
fn held_slot(event: &HostEvent) -> Option<Slot> {
    match event {
        HostEvent::AppearanceChanged(_) => Some(Slot::Appearance),
        HostEvent::DisplaysChanged(displays) => Some(Slot::Displays(
            displays.iter().map(|d| d.id().clone()).collect(),
        )),
        HostEvent::Focus(_) => Some(Slot::Focus),
        HostEvent::System(SystemEvent::ScreenLocked | SystemEvent::ScreenUnlocked) => {
            Some(Slot::Lock)
        }
        HostEvent::System(SystemEvent::WillSleep | SystemEvent::DidWake) => Some(Slot::Sleep),
        HostEvent::System(SystemEvent::FullScreenChanged { display, .. }) => {
            Some(Slot::FullScreen(display.clone()))
        }
        _ => None,
    }
}

impl Held {
    fn keep(&mut self, slot: Slot, event: HostEvent) {
        let place = match slot {
            Slot::Appearance => &mut self.appearance,
            Slot::Displays(connected) => {
                // A display gone takes its full screen with it, so this can't grow.
                self.full_screen.retain(|(id, _)| connected.contains(id));
                &mut self.displays
            }
            Slot::Lock => &mut self.lock,
            Slot::Sleep => &mut self.sleep,
            Slot::Focus => &mut self.focus,
            Slot::FullScreen(display) => {
                self.full_screen.retain(|(id, _)| *id != display);
                self.full_screen.push((display, event));
                return;
            }
        };
        *place = Some(event);
    }

    /// The appearance first, so notches are laid out with it, then the displays, then the rest.
    fn events(&self) -> impl Iterator<Item = &HostEvent> {
        [
            &self.appearance,
            &self.displays,
            &self.lock,
            &self.sleep,
            &self.focus,
        ]
        .into_iter()
        .flatten()
        .chain(self.full_screen.iter().map(|(_, event)| event))
    }
}

impl<L: Logic, F: FnMut() -> L> Supervisor<'_, L, F> {
    /// Runs `work` on the logic, building it first if a crash dropped it; `work` may keep host
    /// state for a rebuild. Returns `false` once the core has stopped for good.
    fn guarded(&mut self, work: impl FnOnce(&mut L, &mut Held)) -> bool {
        let mut work = Some(work);
        loop {
            let panic = match &mut self.logic {
                Some(logic) => {
                    // After the work crashed, the loop only rebuilds the logic; the work is dropped.
                    let Some(work) = work.take() else {
                        return true;
                    };
                    match panic::catch_unwind(AssertUnwindSafe(|| work(logic, &mut self.held))) {
                        Ok(()) => return true,
                        Err(panic) => panic,
                    }
                }
                None => match panic::catch_unwind(AssertUnwindSafe(|| self.build())) {
                    Ok(built) => {
                        self.logic = Some(built);
                        continue;
                    }
                    Err(panic) => panic,
                },
            };
            if !self.recover(&*panic) {
                return false;
            }
        }
    }

    /// Builds the logic and hands it the host state it would otherwise wait for (spec §5.1).
    fn build(&mut self) -> L {
        let mut logic = (self.make)();
        for event in self.held.events() {
            let calls = logic.handle(Input::Host(event.clone()), self.timers);
            self.ports.perform(calls);
        }
        logic
    }

    /// Records a crash, drops the logic, clears the timers and tells the host. Returns whether
    /// to restart; if not, the inbox is closed and emptied.
    fn recover(&mut self, panic: &(dyn Any + Send)) -> bool {
        self.logic = None;
        self.timers.clear();
        let now = self.clock.monotonic();
        self.crashes
            .retain(|&at| now.saturating_sub(at) < CRASH_WINDOW);
        self.crashes.push_back(now);
        let text = panic_text(panic);
        let restart = self.crashes.len() <= MAX_RESTARTS;
        let message = if restart {
            l10n::Message::new("core-crashed-restarted")
        } else {
            l10n::Message::new("core-crashed-stopped").arg("count", self.crashes.len() as u64)
        };
        let notice = HostNotice {
            severity: Severity::Error,
            plugin: None,
            message: l10n::render(&message.arg("error", text)),
        };
        let notifier = &self.ports.notifier;
        // A host that panics while being told about a panic is ignored.
        let _ = panic::catch_unwind(AssertUnwindSafe(|| notifier.notify(notice)));
        if !restart {
            self.shared.inbox.abandon();
        }
        restart
    }
}

fn panic_text(panic: &(dyn Any + Send)) -> &str {
    if let Some(text) = panic.downcast_ref::<&str>() {
        text
    } else if let Some(text) = panic.downcast_ref::<String>() {
        text
    } else {
        "a panic without a message"
    }
}

thread_local! {
    /// Set on the actor thread only: where the panic hook sends that thread's panics.
    static PANIC_LOG: RefCell<Option<Arc<dyn Logger>>> = const { RefCell::new(None) };
}

/// Chains a hook in front of the existing one, once per process: panics on an actor thread go to
/// that core's log; every other thread keeps the previous hook.
fn install_panic_hook() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let logger = PANIC_LOG.with(|slot| slot.borrow().clone());
            let Some(logger) = logger else {
                return previous(info);
            };
            let place = info.location().map(ToString::to_string).unwrap_or_default();
            let message = format!("core panicked at {place}: {}", panic_text(info.payload()));
            logger.log(&Record {
                level: Level::Error,
                plugin: None,
                message: &message,
                fields: &[],
            });
        }));
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{FINAL_WAIT, wait_step};

    /// The most an OS timer is seen to fire late, as a share of its wait: macOS coalesces a
    /// latency tier 2 process's timers by up to half the wait.
    fn latest(wait: Duration) -> Duration {
        wait + wait / 2
    }

    #[test]
    fn a_frame_interval_away_the_wait_wakes_by_the_deadline() {
        let left = Duration::from_nanos(16_666_667);
        let wait = wait_step(left);
        assert!(wait < left);
        assert!(latest(wait) <= left);
    }

    #[test]
    fn waits_shorten_until_the_last_one_ends_close_to_the_deadline() {
        let mut left = Duration::from_secs(60);
        // A minute away takes at most a dozen wake-ups, none past the deadline.
        for _ in 0..12 {
            if left <= FINAL_WAIT {
                break;
            }
            let wait = wait_step(left);
            assert!(latest(wait) <= left, "{wait:?} of {left:?}");
            left -= wait; // woken on time: the most wake-ups
        }
        assert!(left <= FINAL_WAIT, "{left:?} still left");
        assert_eq!(wait_step(left), left);
        assert!(latest(left) - left <= FINAL_WAIT / 2);
    }

    #[test]
    fn the_final_wait_is_the_whole_time_left() {
        assert_eq!(wait_step(FINAL_WAIT), FINAL_WAIT);
        assert_eq!(
            wait_step(Duration::from_micros(1)),
            Duration::from_micros(1)
        );
        assert_eq!(wait_step(Duration::ZERO), Duration::ZERO);
        let just_over = FINAL_WAIT + Duration::from_nanos(3);
        assert_eq!(wait_step(just_over), just_over * 2 / 3);
    }
}
