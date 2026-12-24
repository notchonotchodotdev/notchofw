//! The core's inbox: a bounded queue that host threads send to and the actor thread waits on.
//! Host events are bounded by the capacity; plugins' events have bounds of their own (spec
//! §5.1), so a plugin can't crowd host events out: a plugin's queued renders merge, its queued
//! throws are capped, and what answers the core (loads, call answers, fetch exchanges, decoded
//! images, strikes, crashes, host calls the sandbox already bounds) always gets in.

use std::collections::VecDeque;
use std::sync::PoisonError;
use std::time::Duration;

#[cfg(all(test, loom))]
use loom::sync::{Condvar, Mutex, MutexGuard};
#[cfg(not(all(test, loom)))]
use std::sync::{Condvar, Mutex, MutexGuard};

use notcho_protocol::event::{HostEvent, PointerEvent, PointerKind};
use notcho_protocol::frame::MAX_FRAME_BYTES;
use notcho_protocol::tree::Slot;
use serde_json::{Map, Value as Json};

use crate::actor::{Job, Rejected};
use crate::lifecycle::{PluginEvent, Sent};
use crate::sandbox::{JobError, Outbound};

/// At most this many of a plugin's throws wait in the inbox; more are dropped.
const QUEUED_THROWS: usize = 16;

/// What the actor's inbox carries: the host's events and commands, and what plugin sandboxes
/// send.
#[cfg_attr(all(test, loom), derive(Debug, PartialEq))]
pub(crate) enum Message {
    Host(HostEvent),
    Plugin(PluginEvent),
    Run(Job),
}

// For the models' assertions; two attributes, as on `models` below.
#[cfg(test)]
#[cfg(loom)]
impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Job")
    }
}

#[cfg(test)]
#[cfg(loom)]
impl PartialEq for Job {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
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
    /// plugin's event never is (it may be merged or dropped, see the module docs), nor a host's
    /// command.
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
            Message::Run(job) => state.queue.push_back(Message::Run(job)),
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
        Sent::Outbound(Outbound::Render {
            frame: newer,
            bytes: newer_bytes,
        }) => {
            let mut frames: Vec<(&mut Json, &mut usize)> = queue
                .iter_mut()
                .filter_map(|m| match m {
                    Message::Plugin(queued) if same_plugin(queued) => match &mut queued.sent {
                        Sent::Outbound(Outbound::Render { frame, bytes }) => Some((frame, bytes)),
                        _ => None,
                    },
                    _ => None,
                })
                .collect();
            if let Some((last, last_bytes)) = frames.pop() {
                if let Some(bytes) = merge(last, *last_bytes, newer, *newer_bytes) {
                    *last_bytes = bytes;
                    return false;
                }
                // The merge would be over the core's limit: `newer` goes in on its own, and the
                // queued frames keep only what nothing newer replaces. Each has a `slots` object:
                // a frame without one is replaced by the next, never left behind it.
                let newer = newer.get("slots").and_then(Json::as_object);
                frames
                    .into_iter()
                    .map(|(frame, _)| frame)
                    .chain([last])
                    .filter_map(|frame| frame.get_mut("slots").and_then(Json::as_object_mut))
                    .for_each(|slots| outdate(slots, newer));
                queue.retain(|m| match m {
                    Message::Plugin(queued) if same_plugin(queued) => !matches!(
                        &queued.sent,
                        Sent::Outbound(Outbound::Render { frame, .. })
                            if frame.get("slots").and_then(Json::as_object).is_some_and(Map::is_empty)
                    ),
                    _ => true,
                });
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

/// Merges `newer` into the queued frame `older`, unless the merged frame's JSON would be over
/// [`MAX_FRAME_BYTES`], which the core refuses. Returns the merged frame's length bound, or `None`
/// when it didn't merge. A slot left out of a frame is unchanged (spec §10.1), so `newer`'s slots
/// go over `older`'s. A frame that isn't an object with a `slots` object (which the core refuses
/// anyway) replaces the other whole.
fn merge(
    older: &mut Json,
    older_bytes: usize,
    newer: &mut Json,
    newer_bytes: usize,
) -> Option<usize> {
    let (Some(Json::Object(slots)), Some(Json::Object(newer_slots))) =
        (older.get_mut("slots"), newer.get_mut("slots"))
    else {
        *older = newer.take();
        return Some(newer_bytes);
    };
    // The merged frame is never longer than both frames together, so only a merge that may be
    // over the limit is measured; the rest merge without a copy.
    let bound = older_bytes.saturating_add(newer_bytes);
    if bound <= MAX_FRAME_BYTES {
        slots.append(newer_slots);
        *newer_slots = std::mem::take(slots);
        *older = newer.take();
        return Some(bound);
    }
    let mut merged = slots.clone();
    merged.extend(newer_slots.clone());
    let mut frame = newer.clone();
    frame["slots"] = Json::Object(merged);
    let bytes = frame.to_string().len();
    if bytes > MAX_FRAME_BYTES {
        return None;
    }
    *older = frame;
    Some(bytes)
}

/// Drops from a queued frame's `slots` those `newer` sets, and slots the core doesn't know (it
/// would drop them anyway), so a plugin's queued frames hold at most one copy of each of its few
/// slots, however many frames it sends while the inbox is backed up.
fn outdate(slots: &mut Map<String, Json>, newer: Option<&Map<String, Json>>) {
    slots.retain(|name, _| {
        Slot::ALL.iter().any(|slot| slot.name() == name)
            && !newer.is_some_and(|newer| newer.contains_key(name))
    });
}

/// The size bound on merged frames. The rest of the inbox is tested through the actor
/// (`tests/actor.rs`) and by the loom models below.
#[cfg(test)]
mod tests {
    use super::{Message, admit};
    use crate::lifecycle::{PluginEvent, Sent};
    use crate::network::ImageError;
    use crate::sandbox::Outbound;
    use notcho_protocol::frame::MAX_FRAME_BYTES;
    use serde_json::{Value as Json, json};
    use std::collections::VecDeque;

    const KB: usize = 1024;

    fn render(plugin: &str, frame: Json) -> PluginEvent {
        PluginEvent {
            plugin: plugin.to_owned(),
            generation: 1,
            sent: Sent::Outbound(Outbound::render(frame)),
        }
    }

    /// A frame of `revision` with `slots`, each slot's value a string of the given length.
    fn frame(revision: u64, slots: &[(&str, usize)]) -> Json {
        let slots: serde_json::Map<String, Json> = slots
            .iter()
            .map(|&(name, len)| (name.to_owned(), json!("x".repeat(len))))
            .collect();
        json!({ "revision": revision, "slots": slots })
    }

    /// Each frame queued, as its plugin, revision, and slots with their lengths.
    type Shape = (String, u64, Vec<(String, usize)>);

    /// What the queue holds after `sent`: each render's shape, and `None` for anything else.
    fn queued(sent: Vec<PluginEvent>) -> Vec<Option<Shape>> {
        let mut queue = VecDeque::new();
        for event in sent {
            admit(&mut queue, event);
        }
        queue.into_iter().map(shape_of).collect()
    }

    fn shape_of(message: Message) -> Option<Shape> {
        let Message::Plugin(PluginEvent {
            plugin,
            sent: Sent::Outbound(Outbound::Render { frame, .. }),
            ..
        }) = message
        else {
            return None;
        };
        let slots = frame["slots"].as_object().map_or_else(Vec::new, |slots| {
            slots
                .iter()
                .map(|(name, value)| (name.clone(), value.as_str().map_or(0, str::len)))
                .collect()
        });
        Some((
            plugin,
            frame["revision"].as_u64().unwrap_or_default(),
            slots,
        ))
    }

    fn shape(plugin: &str, revision: u64, slots: &[(&str, usize)]) -> Option<Shape> {
        let slots = slots.iter().map(|&(n, len)| (n.to_owned(), len)).collect();
        Some((plugin.to_owned(), revision, slots))
    }

    #[test]
    fn frames_merge_only_while_the_merged_frame_fits_in_256_kb() {
        let loaded = PluginEvent {
            sent: Sent::Loaded(Ok(())),
            ..render("a", Json::Null)
        };
        let got = queued(vec![
            render("a", frame(1, &[("expanded", 200 * KB), ("junk", 1)])),
            render("a", frame(2, &[("compactLeading", 200 * KB)])),
            loaded,
            render("a", frame(3, &[("compactTrailing", 10 * KB)])),
        ]);
        assert_eq!(
            got,
            [
                shape("a", 1, &[("expanded", 200 * KB)]),
                shape(
                    "a",
                    3,
                    &[("compactLeading", 200 * KB), ("compactTrailing", 10 * KB)]
                ),
                None,
            ]
        );
    }

    #[test]
    fn a_frame_merges_only_into_its_own_plugins_frames() {
        let got = queued(vec![
            render("a", frame(1, &[("expanded", 1)])),
            render("b", frame(1, &[("expanded", 2)])),
        ]);
        assert_eq!(
            got,
            [
                shape("a", 1, &[("expanded", 1)]),
                shape("b", 1, &[("expanded", 2)])
            ]
        );
    }

    #[test]
    fn a_merged_frame_of_exactly_256_kb_merges() {
        let empty = frame(2, &[("compactLeading", 0), ("expanded", 0)])
            .to_string()
            .len();
        let left = MAX_FRAME_BYTES - empty - 100 * KB;
        let sent = |extra| {
            queued(vec![
                render("a", frame(1, &[("expanded", left + extra)])),
                render("a", frame(2, &[("compactLeading", 100 * KB)])),
            ])
        };
        assert_eq!(
            sent(0),
            [shape(
                "a",
                2,
                &[("compactLeading", 100 * KB), ("expanded", left)]
            )]
        );
        assert_eq!(sent(1).len(), 2, "one byte over doesn't merge");
    }

    #[test]
    fn a_queued_frame_left_with_no_slots_is_dropped() {
        let got = queued(vec![
            render("a", frame(1, &[("expanded", 200 * KB), ("junk", 1)])),
            render("b", frame(1, &[("expanded", 200 * KB)])),
            render(
                "a",
                frame(2, &[("compactLeading", 100 * KB), ("expanded", 200 * KB)]),
            ),
        ]);
        assert_eq!(
            got,
            [
                shape("b", 1, &[("expanded", 200 * KB)]),
                shape(
                    "a",
                    2,
                    &[("compactLeading", 100 * KB), ("expanded", 200 * KB)]
                ),
            ]
        );
    }

    #[test]
    fn queued_frames_of_a_plugin_stay_few_however_many_it_sends() {
        let slots = ["expanded", "compactLeading", "compactTrailing"];
        let sent = (0..30)
            .map(|n: u64| {
                let slot = slots[usize::try_from(n % 3).unwrap()];
                render(
                    "a",
                    frame(n, &[(slot, 200 * KB), (&format!("junk{n}"), 50 * KB)]),
                )
            })
            .collect();
        let got = queued(sent);
        assert!(got.len() <= 4, "{} frames queued", got.len());
        assert_eq!(
            got.last(),
            Some(&shape(
                "a",
                29,
                &[("compactTrailing", 200 * KB), ("junk29", 50 * KB)]
            ))
        );
    }

    #[test]
    fn only_the_senders_emptied_frames_are_dropped() {
        let got = queued(vec![
            render("b", frame(1, &[])),
            render("a", frame(1, &[("expanded", 200 * KB)])),
            render("a", frame(2, &[("expanded", 200 * KB)])),
        ]);
        assert_eq!(
            got,
            [shape("b", 1, &[]), shape("a", 2, &[("expanded", 200 * KB)])]
        );
    }

    /// A render of `frame` that claims its JSON is `bytes` long.
    fn claimed(frame: Json, bytes: usize) -> PluginEvent {
        PluginEvent {
            sent: Sent::Outbound(Outbound::Render { frame, bytes }),
            ..render("a", Json::Null)
        }
    }

    #[test]
    fn frames_whose_lengths_sum_to_at_most_256_kb_merge_unmeasured() {
        let big = |revision| frame(revision, &[("expanded", 200 * KB)]);
        let got = queued(vec![
            claimed(big(1), 1),
            claimed(frame(2, &[("compactLeading", 200 * KB)]), 1),
            claimed(big(3), MAX_FRAME_BYTES - 2),
        ]);
        assert_eq!(
            got,
            [shape(
                "a",
                3,
                &[("compactLeading", 200 * KB), ("expanded", 200 * KB)]
            )],
            "the lengths are trusted, and the merged one's is their sum"
        );
        let got = queued(vec![
            claimed(big(1), 1),
            claimed(frame(2, &[("compactLeading", 200 * KB)]), 1),
            claimed(big(3), MAX_FRAME_BYTES - 1),
        ]);
        assert_eq!(got.len(), 2, "one byte over is measured, and doesn't fit");
    }

    #[test]
    fn a_frame_that_cannot_merge_still_replaces_the_queued_one_whole() {
        let got = queued(vec![
            render("a", json!({ "revision": 1, "slots": [] })),
            render("a", frame(2, &[("expanded", 300 * KB)])),
            render("a", frame(3, &[("compactLeading", 10 * KB)])),
        ]);
        assert_eq!(
            got,
            [
                shape("a", 2, &[("expanded", 300 * KB)]),
                shape("a", 3, &[("compactLeading", 10 * KB)]),
            ]
        );
    }

    #[test]
    fn decoded_images_always_get_in() {
        let decoded = |n: usize| PluginEvent {
            sent: Sent::Decoded(
                format!("https://a.example/{n}.png"),
                Err(ImageError::TooLarge),
            ),
            ..render("a", Json::Null)
        };
        let sent: Vec<_> = (0..2 * super::QUEUED_THROWS).map(decoded).collect();
        assert_eq!(queued(sent).len(), 2 * super::QUEUED_THROWS);
    }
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
