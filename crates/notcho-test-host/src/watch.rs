//! Keeps the sandboxes the core's lifecycle starts within the session's reach, so it can wait for
//! each to settle. The lifecycle owns them; the session only watches.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use notcho_protocol::bridge::{HostError, LoadInfo};
use notcho_protocol::event::RequestId;
use notcho_sandbox::{Answered, Done, Load, NextDeadline, Outbox, Sandbox, ScriptEngine};
use serde_json::Value as Json;

use crate::mocks::lock;

/// Starts sandboxes on `engine` and keeps a weak handle on each, by a serial of its own.
pub struct Watch {
    engine: Box<dyn ScriptEngine>,
    started: Mutex<Started>,
}

#[derive(Default)]
struct Started {
    serial: u64,
    sandboxes: BTreeMap<u64, (String, Weak<Watched>)>,
}

/// A sandbox, and how often the core has sent it something: a settle that saw this change
/// meanwhile didn't see the sandbox's answer to it.
pub struct Watched {
    // Locked only on the session's thread, so never contended: it makes the handle `Send`.
    sandbox: Mutex<Box<dyn Sandbox>>,
    sent: AtomicU64,
}

impl Watched {
    /// How many calls, replies and wakes the sandbox has been sent.
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::SeqCst)
    }

    /// Asks for the plugin's next timer deadline, once its queued jobs and due timers have run.
    pub fn next_deadline(&self, answered: NextDeadline) {
        lock(&self.sandbox).next_deadline(answered);
    }

    /// Sends the sandbox something with `send`, counted.
    fn send(&self, send: impl FnOnce(&dyn Sandbox)) {
        self.sent.fetch_add(1, Ordering::SeqCst);
        send(&**lock(&self.sandbox));
    }
}

impl Watch {
    pub fn new(engine: Box<dyn ScriptEngine>) -> Self {
        Self {
            engine,
            started: Mutex::default(),
        }
    }

    /// The running sandboxes, by serial, with their plugin's id; ones the lifecycle dropped are
    /// forgotten.
    pub fn running(&self) -> Vec<(u64, String, Arc<Watched>)> {
        let mut started = lock(&self.started);
        started
            .sandboxes
            .retain(|_, (_, weak)| weak.strong_count() > 0);
        let running = started.sandboxes.iter();
        running
            .filter_map(|(&serial, (plugin, weak))| Some((serial, plugin.clone(), weak.upgrade()?)))
            .collect()
    }

    /// Counts something sent to every running sandbox, so a settle asked before is stale.
    pub fn touch(&self) {
        for (_, _, sandbox) in self.running() {
            sandbox.sent.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Whether `plugin` has a running sandbox.
    pub fn runs(&self, plugin: &str) -> bool {
        self.running().iter().any(|(_, id, _)| id == plugin)
    }
}

impl ScriptEngine for Watch {
    fn start(&self, load: Load, loaded: Done, outbox: Outbox) -> Box<dyn Sandbox> {
        let plugin = load.plugin.clone();
        let watched = Arc::new(Watched {
            sandbox: Mutex::new(self.engine.start(load, loaded, outbox)),
            sent: AtomicU64::new(0),
        });
        let mut started = lock(&self.started);
        started.serial += 1;
        let serial = started.serial;
        let weak = Arc::downgrade(&watched);
        started.sandboxes.insert(serial, (plugin, weak));
        Box::new(Handle(watched))
    }
}

/// The lifecycle's hold on a watched sandbox: dropping it stops the sandbox.
struct Handle(Arc<Watched>);

impl Sandbox for Handle {
    fn call(&self, method: String, args: Vec<Json>, answered: Answered) {
        self.0.send(|sandbox| sandbox.call(method, args, answered));
    }

    fn on_load(&self, info: &LoadInfo, answered: Answered) {
        self.0.send(|sandbox| sandbox.on_load(info, answered));
    }

    fn reply(&self, id: RequestId, outcome: Result<Json, HostError>) {
        self.0.send(|sandbox| sandbox.reply(id, outcome));
    }

    fn wake(&self) {
        self.0.send(|sandbox| sandbox.wake());
    }
}
