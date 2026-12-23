//! The core's inbox: a bounded queue that host threads send to and the actor thread waits on.
//! Host events are bounded by the capacity; plugins' events have bounds of their own (spec
//! §5.1), so a plugin can't crowd host events out: a plugin's queued renders merge, its queued
//! throws are capped, and what answers the core (loads, call answers, fetch exchanges, strikes,
//! crashes, host calls the sandbox already bounds) always gets in.

use std::collections::VecDeque;
use std::sync::PoisonError;
use std::time::Duration;

#[cfg(all(test, loom))]
use loom::sync::{Condvar, Mutex, MutexGuard};
#[cfg(not(all(test, loom)))]
use std::sync::{Condvar, Mutex, MutexGuard};

use notcho_protocol::event::{HostEvent, PointerEvent, PointerKind};
use serde_json::Value as Json;

use crate::actor::Rejected;
use crate::lifecycle::{PluginEvent, Sent};
use crate::sandbox::{JobError, Outbound};

/// At most this many of a plugin's throws wait in the inbox; more are dropped.
const QUEUED_THROWS: usize = 16;

/// What the actor's inbox carries: the host's events and what plugin sandboxes send.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Message {
    Host(HostEvent),
    Plugin(PluginEvent),
}

struct State {
    queue: VecDeque<Message>,
    open: bool,
    /// How many of `queue` are host events.
    host: usize,
}

pub(crate) struct Inbox {
    state: Mutex<State>,
    ready: Condvar,
    capacity: usize,
}

impl Inbox {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            state: Mutex::new(State {
                queue: VecDeque::new(),
                open: true,
                host: 0,
            }),
            ready: Condvar::new(),
            capacity,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues `event`. A pointer move replaces a move for the same display that is the last host
    /// event queued, so moves never fill the inbox; a host event past the capacity is refused. A
    /// plugin's event never is (it may be merged or dropped, see the module docs).
    pub(crate) fn send(&self, event: Message) -> Result<(), Rejected> {
        let mut state = self.state();
        if !state.open {
            return Err(Rejected::ShutDown);
        }
        match event {
            Message::Host(host) => {
                if let Some(display) = move_display(&host)
                    && let Some(Message::Host(last)) = state
                        .queue
                        .iter_mut()
                        .rfind(|m| matches!(m, Message::Host(_)))
                    && move_display(last) == Some(display)
                {
                    *last = host;
                    return Ok(());
                }
                if state.host >= self.capacity {
                    return Err(Rejected::Full);
                }
                state.host += 1;
                state.queue.push_back(Message::Host(host));
            }
            Message::Plugin(event) => {
                if !admit(&mut state.queue, event) {
                    return Ok(());
                }
            }
        }
        drop(state);
        self.ready.notify_one();
        Ok(())
    }

    /// Takes no more messages; those queued are still handed out.
    pub(crate) fn close(&self) {
        self.state().open = false;
        self.ready.notify_one();
    }

    /// Takes no more messages and drops those queued.
    pub(crate) fn abandon(&self) {
        let mut state = self.state();
        state.open = false;
        state.queue.clear();
        state.host = 0;
    }

    /// Waits for a message, for the inbox to close, or until `time_left` says a timer is due:
    /// `None` means no timer, so wait for a message. Returns the message, if any, and whether
    /// the inbox is closed with nothing left to hand out.
    pub(crate) fn next(&self, time_left: impl Fn() -> Option<Duration>) -> (Option<Message>, bool) {
        let mut state = self.state();
        while state.queue.is_empty() && state.open {
            state = match time_left() {
                None => self
                    .ready
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(left) if left.is_zero() => break,
                Some(left) => {
                    self.ready
                        .wait_timeout(state, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
        let message = state.queue.pop_front();
        if let Some(Message::Host(_)) = message {
            state.host -= 1;
        }
        (message, !state.open && state.queue.is_empty())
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

/// Queues a plugin's `event`, unless it merges into a queued one or is a throw past
/// [`QUEUED_THROWS`]. Returns whether it was queued.
fn admit(queue: &mut VecDeque<Message>, mut event: PluginEvent) -> bool {
    let PluginEvent {
        plugin,
        generation,
        sent,
    } = &mut event;
    let same_plugin =
        |queued: &PluginEvent| queued.plugin == *plugin && queued.generation == *generation;
    match sent {
        Sent::Outbound(Outbound::Render(newer)) => {
            let queued = queue.iter_mut().find_map(|m| match m {
                Message::Plugin(queued) if same_plugin(queued) => match &mut queued.sent {
                    Sent::Outbound(Outbound::Render(frame)) => Some(frame),
                    _ => None,
                },
                _ => None,
            });
            if let Some(queued) = queued {
                merge(queued, newer.take());
                return false;
            }
        }
        Sent::Outbound(Outbound::Failed(JobError::Threw(_))) => {
            let throws = queue
                .iter()
                .filter(|m| {
                    matches!(m, Message::Plugin(queued) if same_plugin(queued)
                        && matches!(queued.sent, Sent::Outbound(Outbound::Failed(JobError::Threw(_)))))
                })
                .count();
            if throws >= QUEUED_THROWS {
                return false;
            }
        }
        _ => {}
    }
    queue.push_back(Message::Plugin(event));
    true
}

/// Merges `newer` into the queued frame `older`: a slot left out of a frame is unchanged (spec
/// §10.1), so `newer`'s slots go over `older`'s. A frame that isn't an object with a `slots`
/// object (which the core refuses anyway) replaces the other whole.
// shortcut: two partial frames under 256 KB each can merge into one over it, which the core then
// refuses; only while the inbox is backed up. Cap the merge by size if that shows up in practice.
fn merge(older: &mut Json, mut newer: Json) {
    if let (Some(Json::Object(slots)), Some(Json::Object(newer_slots))) = (
        older.get_mut("slots").map(Json::take),
        newer.get_mut("slots"),
    ) {
        let mut merged = slots;
        merged.append(newer_slots);
        *newer_slots = merged;
    }
    *older = newer;
}

/// Every interleaving of two producers and one consumer (spec §5.1). Run by `bun run test`, or
/// `RUSTFLAGS="--cfg loom" cargo test -p notcho-core --lib --release`.
// Two attributes rather than `all(test, loom)`: cargo-mutants skips only a plain `cfg(test)`.
#[cfg(test)]
#[cfg(loom)]
mod models {
    use super::{Inbox, Message};
    use crate::actor::Rejected;
    use loom::sync::Arc;
    use loom::thread;
    use notcho_protocol::event::{HostEvent, Key, KeyEvent, Modifiers, PointerEvent, PointerKind};
    use notcho_protocol::geometry::{DisplayId, Point};

    fn key(n: u8) -> Message {
        Message::Host(HostEvent::Key(KeyEvent {
            key: Key::Function(n),
            modifiers: Modifiers::default(),
        }))
    }

    fn moved(x: f64) -> Message {
        Message::Host(HostEvent::Pointer(PointerEvent {
            display: DisplayId::new("main").unwrap(),
            kind: PointerKind::Move(Point::new(x, 1.0).unwrap()),
        }))
    }

    fn x(event: &Message) -> Option<f64> {
        match event {
            Message::Host(HostEvent::Pointer(PointerEvent {
                kind: PointerKind::Move(point),
                ..
            })) => Some(point.x()),
            _ => None,
        }
    }

    /// Takes messages until the inbox says it is shutting down.
    fn drain(inbox: &Inbox) -> Vec<Message> {
        let mut got = Vec::new();
        loop {
            let (message, stopping) = inbox.next(|| None);
            got.extend(message);
            if stopping {
                return got;
            }
        }
    }

    type Sent = Vec<Result<(), Rejected>>;

    /// Runs `a` on a second producer thread and `b` on this one while a consumer drains the
    /// inbox, then closes it. Returns each producer's send results and what the consumer got.
    fn race(capacity: usize, a: Vec<Message>, b: Vec<Message>) -> (Sent, Sent, Vec<Message>) {
        let inbox = Arc::new(Inbox::new(capacity));
        let consumer = {
            let inbox = Arc::clone(&inbox);
            thread::spawn(move || drain(&inbox))
        };
        let producer = {
            let inbox = Arc::clone(&inbox);
            thread::spawn(move || a.into_iter().map(|e| inbox.send(e)).collect())
        };
        let sent_b = b.into_iter().map(|e| inbox.send(e)).collect();
        let sent_a = producer.join().unwrap();
        inbox.close();
        (sent_a, sent_b, consumer.join().unwrap())
    }

    #[test]
    fn every_message_arrives_once_and_each_producer_keeps_its_order() {
        loom::model(|| {
            let (a, b, got) = race(8, vec![key(1), key(2)], vec![key(3)]);
            assert!(a.iter().chain(&b).all(Result::is_ok));
            assert_eq!(got.len(), 3);
            for k in [key(1), key(2), key(3)] {
                assert_eq!(got.iter().filter(|e| **e == k).count(), 1);
            }
            let at = |k| got.iter().position(|e| *e == k).unwrap();
            assert!(at(key(1)) < at(key(2)));
        });
    }

    #[test]
    fn a_waiting_consumer_wakes_for_every_message() {
        loom::model(|| {
            let inbox = Arc::new(Inbox::new(8));
            let consumer = {
                let inbox = Arc::clone(&inbox);
                thread::spawn(move || [inbox.next(|| None), inbox.next(|| None)])
            };
            let producer = {
                let inbox = Arc::clone(&inbox);
                thread::spawn(move || inbox.send(key(1)))
            };
            inbox.send(key(2)).unwrap();
            producer.join().unwrap().unwrap();
            let got = consumer.join().unwrap();
            assert!(
                got.iter()
                    .all(|(message, stopping)| message.is_some() && !stopping)
            );
        });
    }

    #[test]
    fn coalescing_never_loses_the_newest_move() {
        loom::model(|| {
            let (_, _, got) = race(8, vec![moved(1.0), moved(2.0)], vec![key(1)]);
            let moves: Vec<f64> = got.iter().filter_map(x).collect();
            assert!(moves == [2.0] || moves == [1.0, 2.0], "{moves:?}");
            assert_eq!(got.iter().filter(|e| **e == key(1)).count(), 1);
        });
    }

    #[test]
    fn a_full_inbox_rejects_exactly_what_it_does_not_deliver() {
        loom::model(|| {
            let (a, b, got) = race(1, vec![key(1)], vec![key(2)]);
            let sent: Vec<_> = a.into_iter().chain(b).collect();
            assert!(
                sent.iter()
                    .all(|r| *r == Ok(()) || *r == Err(Rejected::Full))
            );
            assert!(!got.is_empty());
            assert_eq!(got.len(), sent.iter().filter(|r| r.is_ok()).count());
        });
    }

    #[test]
    fn a_send_racing_shutdown_is_either_delivered_or_refused() {
        loom::model(|| {
            let inbox = Arc::new(Inbox::new(8));
            let consumer = {
                let inbox = Arc::clone(&inbox);
                thread::spawn(move || drain(&inbox))
            };
            let producer = {
                let inbox = Arc::clone(&inbox);
                thread::spawn(move || inbox.send(key(1)))
            };
            inbox.close();
            let sent = producer.join().unwrap();
            let got = consumer.join().unwrap();
            assert_eq!(sent.is_ok(), got == [key(1)], "{sent:?} {got:?}");
            assert!(sent.is_ok() || sent == Err(Rejected::ShutDown));
        });
    }
}
