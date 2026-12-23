//! Drives [`transition`]: keeps the state, arms the machine's timers on the [`Scheduler`] port and
//! turns their expiry back into events.

use std::collections::HashMap;

use notcho_protocol::frame::Animation;

use super::{Context, Effect, Event, Notch, Timer, transition};
use crate::scheduler::{Scheduler, TimerId};

/// The state machine with its running timers.
#[derive(Debug, Default)]
pub struct Machine {
    notch: Notch,
    armed: HashMap<Timer, TimerId>,
}

impl Machine {
    /// A machine in `notch`, with no timers running.
    #[must_use]
    pub fn new(notch: Notch) -> Self {
        Self {
            notch,
            armed: HashMap::new(),
        }
    }

    #[must_use]
    pub fn notch(&self) -> Notch {
        self.notch
    }

    /// Whether `id` is one of this machine's running timers.
    #[must_use]
    pub fn armed(&self, id: TimerId) -> bool {
        self.armed.values().any(|armed| *armed == id)
    }

    /// Cancels every running timer, for a machine that goes away.
    pub fn stop(&mut self, timers: &dyn Scheduler) {
        for (_, id) in self.armed.drain() {
            timers.cancel(id);
        }
    }

    /// Handles `event`, arming and cancelling timers on `timers`. Returns the animation to send
    /// hosts the new state with, if the transition presents one.
    pub fn handle(
        &mut self,
        event: &Event,
        context: &Context,
        timers: &dyn Scheduler,
    ) -> Option<Animation> {
        let (notch, effects) = transition(self.notch, event, context);
        self.notch = notch;
        let mut presented = None;
        for effect in effects {
            match effect {
                Effect::Start(timer, delay) => {
                    self.disarm(timer, timers);
                    self.armed.insert(timer, timers.set_timeout(delay));
                }
                Effect::Cancel(timer) => self.disarm(timer, timers),
                Effect::Present(animation) => presented = Some(animation),
            }
        }
        presented
    }

    /// Handles a fired timer as [`Event::Elapsed`]; a timer the machine didn't arm is ignored.
    pub fn fire(
        &mut self,
        id: TimerId,
        context: &Context,
        timers: &dyn Scheduler,
    ) -> Option<Animation> {
        let timer = *self.armed.iter().find(|(_, armed)| **armed == id)?.0;
        self.armed.remove(&timer);
        self.handle(&Event::Elapsed(timer), context, timers)
    }

    fn disarm(&mut self, timer: Timer, timers: &dyn Scheduler) {
        if let Some(id) = self.armed.remove(&timer) {
            timers.cancel(id);
        }
    }
}
