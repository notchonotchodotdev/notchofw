//! The core actor (spec §5.1) and composition root. One thread owns the [`Logic`] and handles one
//! input at a time: host events from the inbox, in FIFO order, and timers as they fall due. The
//! logic answers with host calls, which the actor performs with no lock held, so a host may call
//! back into [`Core`] from inside a port call. Every `Core` method only enqueues.
//!
//! The actor waits on a condition variable until the next deadline in [`Clock`] time or a new
//! message, whichever is first, and recomputes the wait after every pass (ADR 0004). After a
//! sleep, the host's did-wake event wakes it, and overdue timers fire before that event.
//!
//! A panic while handling an input or performing its effects is caught (ADR 0006). The host gets
//! an error notice, every timer is cleared, and the logic is built again from scratch, as on a
//! fresh start. A fourth crash within a minute stops the core instead. On the actor thread, the
//! panic hook writes panics to the core log rather than stderr.

use std::any::Any;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use notcho_protocol::event::{HostEvent, PointerEvent, PointerKind};

use crate::clock::Clock;
use crate::host::{
    ClipboardPort, HostCall, HostNotice, Notifier, PermissionPrompter, Presenter, Severity,
    UrlOpener,
};
use crate::log::{Level, Logger, Record};
use crate::scheduler::{Scheduler, TimerId};

/// What the logic is asked to handle.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Host(HostEvent),
    Timer(TimerId),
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
                HostCall::ReadText(id) => self.clipboard.read_text(id),
                HostCall::WriteText(text) => self.clipboard.write_text(text),
                HostCall::Open(url) => self.urls.open(url),
                HostCall::Prompt(request) => self.prompter.prompt(request),
                HostCall::Notify(notice) => self.notifier.notify(notice),
            }
        }
    }
}

/// Why [`Core::send`] refused a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    /// The inbox is at capacity; the message was dropped.
    Full,
    /// The core has shut down; the message was ignored.
    ShutDown,
}

struct Inbox {
    queue: VecDeque<HostEvent>,
    open: bool,
}

struct Shared {
    inbox: Mutex<Inbox>,
    ready: Condvar,
    capacity: usize,
    actor: Mutex<Option<JoinHandle<()>>>,
}

impl Shared {
    fn inbox(&self) -> MutexGuard<'_, Inbox> {
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A handle to the running core; clones share it.
#[derive(Clone)]
pub struct Core(Arc<Shared>);

impl Core {
    /// Starts the actor thread. `make` builds the logic from persisted state; it runs on the actor
    /// thread at start and again after every crash. `clock` must be the clock `timers` keeps its
    /// deadlines in.
    pub fn start<L: Logic>(
        make: impl FnMut() -> L + Send + 'static,
        ports: Ports,
        timers: Arc<dyn Scheduler>,
        clock: Arc<dyn Clock>,
        logger: Arc<dyn Logger>,
        capacity: usize,
    ) -> Self {
        let shared = Arc::new(Shared {
            inbox: Mutex::new(Inbox {
                queue: VecDeque::new(),
                open: true,
            }),
            ready: Condvar::new(),
            capacity,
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
        Self(shared)
    }

    /// Queues `event` and returns at once. A pointer move replaces a move for the same display
    /// at the back of the inbox, so moves never fill it.
    pub fn send(&self, event: HostEvent) -> Result<(), Rejected> {
        let mut inbox = self.0.inbox();
        if !inbox.open {
            return Err(Rejected::ShutDown);
        }
        if let Some(display) = move_display(&event)
            && let Some(last) = inbox.queue.back_mut()
            && move_display(last) == Some(display)
        {
            *last = event;
            return Ok(());
        }
        if inbox.queue.len() >= self.0.capacity {
            return Err(Rejected::Full);
        }
        inbox.queue.push_back(event);
        drop(inbox);
        self.0.ready.notify_one();
        Ok(())
    }

    /// Stops taking messages; the actor handles what is queued, then stops. Returns at once.
    pub fn shutdown(&self) {
        self.0.inbox().open = false;
        self.0.ready.notify_one();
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

fn move_display(event: &HostEvent) -> Option<&str> {
    match event {
        HostEvent::Pointer(PointerEvent {
            display,
            kind: PointerKind::Move(_),
        }) => Some(display.as_str()),
        _ => None,
    }
}

/// Crashes allowed within [`CRASH_WINDOW`] that still restart the core; one more stops it.
const MAX_RESTARTS: usize = 3;
const CRASH_WINDOW: Duration = Duration::from_secs(60);

fn run<L: Logic>(
    shared: &Shared,
    make: impl FnMut() -> L,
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
        make,
        logic: None,
        crashes: VecDeque::new(),
    };
    loop {
        let (message, stopping) = next_message(shared, timers, clock);
        // Each input is guarded on its own, so a crash loses only the input that caused it.
        let running = core.guarded(|logic| {
            timers.fire_due(&mut |id| ports.perform(logic.handle(Input::Timer(id), timers)));
        }) && message.is_none_or(|event| {
            core.guarded(|logic| ports.perform(logic.handle(Input::Host(event), timers)))
        });
        if !running || stopping {
            return;
        }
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
}

impl<L: Logic, F: FnMut() -> L> Supervisor<'_, L, F> {
    /// Runs `work` on the logic, building it first if a crash dropped it. Returns `false` once
    /// the core has stopped for good.
    fn guarded(&mut self, work: impl FnOnce(&mut L)) -> bool {
        let mut work = Some(work);
        loop {
            let panic = match &mut self.logic {
                Some(logic) => {
                    // After the work crashed, the loop only rebuilds the logic; the work is dropped.
                    let Some(work) = work.take() else {
                        return true;
                    };
                    match panic::catch_unwind(AssertUnwindSafe(|| work(logic))) {
                        Ok(()) => return true,
                        Err(panic) => panic,
                    }
                }
                None => match panic::catch_unwind(AssertUnwindSafe(&mut self.make)) {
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
            format!("the core crashed and restarted: {text}")
        } else {
            format!(
                "the core crashed {} times in a minute and stopped: {text}",
                self.crashes.len()
            )
        };
        let notice = HostNotice {
            severity: Severity::Error,
            plugin: None,
            message,
        };
        let notifier = &self.ports.notifier;
        // A host that panics while being told about a panic is ignored.
        let _ = panic::catch_unwind(AssertUnwindSafe(|| notifier.notify(notice)));
        if !restart {
            let mut inbox = self.shared.inbox();
            inbox.open = false;
            inbox.queue.clear();
        }
        restart
    }
}

/// Waits for a message or a due timer. Returns the message, if any, and whether the core is
/// shutting down with nothing left to handle.
fn next_message(
    shared: &Shared,
    timers: &dyn Scheduler,
    clock: &dyn Clock,
) -> (Option<HostEvent>, bool) {
    let mut inbox = shared.inbox();
    while inbox.queue.is_empty() && inbox.open {
        let Some(deadline) = timers.next_deadline() else {
            inbox = shared
                .ready
                .wait(inbox)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        let now = clock.monotonic();
        if deadline <= now {
            break;
        }
        inbox = shared
            .ready
            .wait_timeout(inbox, deadline - now)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    let message = inbox.queue.pop_front();
    (message, !inbox.open && inbox.queue.is_empty())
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
