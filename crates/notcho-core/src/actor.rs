//! The core actor (spec §5.1) and composition root. One thread owns the [`Logic`] and handles one
//! input at a time: host events from the inbox, in FIFO order, and timers as they fall due. The
//! logic answers with host calls, which the actor performs with no lock held, so a host may call
//! back into [`Core`] from inside a port call. Every `Core` method only enqueues.
//!
//! The actor waits on a condition variable until the next deadline in [`Clock`] time or a new
//! message, whichever is first, and recomputes the wait after every pass (ADR 0004). After a
//! sleep, the host's did-wake event wakes it, and overdue timers fire before that event.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use notcho_protocol::event::{HostEvent, PointerEvent, PointerKind};

use crate::clock::Clock;
use crate::host::{ClipboardPort, HostCall, Notifier, PermissionPrompter, Presenter, UrlOpener};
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
    /// Starts the actor thread. `clock` must be the clock `timers` keeps its deadlines in.
    pub fn start(
        logic: impl Logic,
        ports: Ports,
        timers: Arc<dyn Scheduler>,
        clock: Arc<dyn Clock>,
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
                move || run(&shared, logic, &ports, &*timers, &*clock)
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

fn run(
    shared: &Shared,
    mut logic: impl Logic,
    ports: &Ports,
    timers: &dyn Scheduler,
    clock: &dyn Clock,
) {
    loop {
        let (message, stopping) = {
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
        };
        timers.fire_due(&mut |id| ports.perform(logic.handle(Input::Timer(id), timers)));
        if let Some(event) = message {
            ports.perform(logic.handle(Input::Host(event), timers));
        }
        if stopping {
            return;
        }
    }
}
