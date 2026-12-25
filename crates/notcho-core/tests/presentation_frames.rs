//! Render frames (spec §10.1, §10.2, §9.5): at most 60 frames a second per plugin, coalesced to
//! the latest, carrying only the slots that are visible when they go.

use std::time::Duration;

use notcho_core::presentation::{FRAME_INTERVAL, Frames, Sequence, Visible};
use notcho_protocol::frame::{RenderFrame, Seq};
use notcho_protocol::tree::{Mode, Slot};
use serde_json::{Value, json};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A frame from `plugin` with `slots` as the plugin sends them.
fn frame(plugin: &str, revision: u64, slots: Value) -> RenderFrame {
    let json = json!({ "revision": revision, "slots": slots }).to_string();
    RenderFrame::parse(Seq::default(), plugin, &json, Mode::Dev)
        .unwrap()
        .0
}

fn text(value: &str) -> Value {
    json!({ "type": "Text", "props": { "value": value } })
}

/// The compact slots of `owner` and nothing else.
fn compact(owner: &str) -> Visible<'_> {
    Visible {
        compact: Some(owner),
        page: None,
    }
}

fn page(plugin: &str) -> Visible<'_> {
    Visible {
        compact: None,
        page: Some(plugin),
    }
}

fn slots(frame: &RenderFrame) -> Vec<Slot> {
    frame.slots.keys().copied().collect()
}

#[test]
fn a_plugins_first_frame_goes_at_once() {
    let mut frames = Frames::default();
    let due = frames.push(frame("a", 1, json!({ "compactLeading": text("1") })), ms(5));
    assert_eq!(due, ms(5));
    let sent = frames.take(compact("a"), ms(5), &Sequence::default());
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].plugin, "a");
    assert_eq!(sent[0].revision, 1);
    assert_eq!(slots(&sent[0]), [Slot::CompactLeading]);
}

#[test]
fn the_core_stamps_each_frame_as_it_goes() {
    let mut frames = Frames::default();
    let seq = Sequence::default();
    seq.stamp();
    frames.push(frame("a", 1, json!({ "compactLeading": text("a") })), ms(0));
    frames.push(frame("b", 1, json!({ "compactLeading": text("b") })), ms(0));
    let visible = Visible {
        compact: Some("a"),
        page: Some("b"),
    };
    let sent = frames.take(visible, ms(0), &seq);
    let seqs: Vec<u64> = sent.iter().map(|f| f.seq.get()).collect();
    assert_eq!(seqs.len(), 1, "b's compact slot isn't visible: {sent:?}");
    assert_eq!(seqs, [2]);
}

#[test]
fn a_frame_within_the_interval_waits_until_it_ends() {
    let mut frames = Frames::default();
    let seq = Sequence::default();
    frames.push(frame("a", 1, json!({ "compactLeading": text("1") })), ms(0));
    frames.take(compact("a"), ms(0), &seq);
    let due = frames.push(frame("a", 2, json!({ "compactLeading": text("2") })), ms(4));
    assert_eq!(due, FRAME_INTERVAL);
    assert!(frames.take(compact("a"), ms(16), &seq).is_empty());
    let sent = frames.take(compact("a"), FRAME_INTERVAL, &seq);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].revision, 2);
    assert!(
        frames
            .take(compact("a"), FRAME_INTERVAL * 3, &seq)
            .is_empty(),
        "a frame goes once"
    );
}

#[test]
fn the_interval_is_one_sixtieth_of_a_second() {
    assert_eq!(FRAME_INTERVAL.as_nanos(), 16_666_667);
}

#[test]
fn two_hundred_frames_in_a_second_leave_only_the_latest_each_interval() {
    let mut frames = Frames::default();
    let seq = Sequence::default();
    let mut due = None;
    let mut pushed = 0;
    let mut sent: Vec<(Duration, u64)> = Vec::new();
    for tick in 0..=1_050 {
        let now = ms(tick);
        if tick % 5 == 0 && pushed < 200 {
            pushed += 1;
            let at = frames.push(frame("a", pushed, json!({ "expanded": text("x") })), now);
            due = Some(due.map_or(at, |due: Duration| due.min(at)));
        }
        if due.is_some_and(|due| due <= now) {
            due = None;
            for f in frames.take(page("a"), now, &seq) {
                assert_eq!(f.revision, pushed, "the latest frame goes, at {now:?}");
                sent.push((now, f.revision));
            }
        }
    }
    // Each goes on the first 1 ms tick at or after its slot, so two can be closer than an
    // interval by less than a tick, but no closer.
    assert!(
        sent.windows(2)
            .all(|w| w[1].0 - w[0].0 > FRAME_INTERVAL - ms(1)),
        "{sent:?}"
    );
    assert!((59..=61).contains(&sent.len()), "{} frames", sent.len());
    assert_eq!(
        sent.last().map(|s| s.1),
        Some(200),
        "the last frame isn't lost"
    );
}

#[test]
fn coalescing_keeps_slots_the_later_frame_left_out() {
    let mut frames = Frames::default();
    let seq = Sequence::default();
    frames.push(frame("a", 1, json!({ "compactLeading": text("x") })), ms(0));
    frames.take(compact("a"), ms(0), &seq);
    frames.push(
        frame(
            "a",
            2,
            json!({ "compactLeading": text("old"), "compactTrailing": text("t") }),
        ),
        ms(1),
    );
    frames.push(frame("a", 3, json!({ "compactLeading": null })), ms(2));
    let sent = frames.take(compact("a"), FRAME_INTERVAL, &seq);
    assert_eq!(sent.len(), 1);
    let expected = frame(
        "a",
        3,
        json!({ "compactLeading": null, "compactTrailing": text("t") }),
    );
    assert_eq!(sent[0].revision, 3);
    assert_eq!(sent[0].slots, expected.slots);
}

#[test]
fn a_slot_that_is_not_visible_is_dropped() {
    let mut frames = Frames::default();
    let seq = Sequence::default();
    frames.push(
        frame(
            "a",
            1,
            json!({ "compactLeading": text("l"), "compactTrailing": text("t"), "expanded": text("e") }),
        ),
        ms(0),
    );
    let sent = frames.take(page("a"), ms(0), &seq);
    assert_eq!(slots(&sent[0]), [Slot::Expanded]);

    frames.push(
        frame("a", 2, json!({ "expanded": text("e") })),
        FRAME_INTERVAL,
    );
    let sent = frames.take(compact("a"), FRAME_INTERVAL, &seq);
    assert!(sent.is_empty(), "nothing visible is left: {sent:?}");
}

#[test]
fn hidden_drops_every_frame() {
    let mut frames = Frames::default();
    frames.push(
        frame(
            "a",
            1,
            json!({ "compactLeading": text("l"), "expanded": text("e") }),
        ),
        ms(0),
    );
    let sent = frames.take(Visible::default(), ms(0), &Sequence::default());
    assert!(sent.is_empty());
}

#[test]
fn a_dropped_frame_does_not_hold_back_the_next() {
    let mut frames = Frames::default();
    let seq = Sequence::default();
    frames.push(frame("a", 1, json!({ "expanded": text("e") })), ms(0));
    assert!(frames.take(compact("a"), ms(0), &seq).is_empty());
    let due = frames.push(frame("a", 2, json!({ "compactLeading": text("l") })), ms(1));
    assert_eq!(
        due,
        ms(1),
        "nothing went, so nothing counts against the rate"
    );
    assert_eq!(frames.take(compact("a"), ms(1), &seq).len(), 1);
}

#[test]
fn an_owner_change_mid_frame_sends_what_is_visible_when_the_frame_goes() {
    let mut frames = Frames::default();
    let seq = Sequence::default();
    frames.push(frame("a", 1, json!({ "compactLeading": text("a") })), ms(0));
    frames.push(frame("b", 1, json!({ "compactLeading": text("b") })), ms(0));
    frames.take(compact("a"), ms(0), &seq);
    frames.push(
        frame("a", 2, json!({ "compactLeading": text("a2") })),
        ms(1),
    );
    frames.push(
        frame("b", 2, json!({ "compactLeading": text("b2") })),
        ms(1),
    );
    // b took the compact slots before the frames went.
    let sent = frames.take(compact("b"), FRAME_INTERVAL, &seq);
    let plugins: Vec<(&str, u64)> = sent
        .iter()
        .map(|f| (f.plugin.as_str(), f.revision))
        .collect();
    assert_eq!(plugins, [("b", 2)], "a's frame is dropped, b's goes");
}

#[test]
fn each_plugin_has_its_own_interval() {
    let mut frames = Frames::default();
    let seq = Sequence::default();
    let visible = Visible {
        compact: Some("a"),
        page: Some("b"),
    };
    frames.push(frame("a", 1, json!({ "compactLeading": text("a") })), ms(0));
    frames.take(visible, ms(0), &seq);
    assert_eq!(
        frames.push(frame("b", 1, json!({ "expanded": text("b") })), ms(1)),
        ms(1)
    );
    let sent = frames.take(visible, ms(1), &seq);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].plugin, "b");
}

// ---- Pacing: each slot follows the last slot, not when the frame went (T-1861) -----------------

/// Sends `a`'s frame pushed at `pushed`, taking it at `taken`; returns when its next one is due.
fn send_then_next(
    frames: &mut Frames,
    revision: u64,
    pushed: Duration,
    taken: Duration,
) -> Duration {
    let seq = Sequence::default();
    frames.push(
        frame("a", revision, json!({ "expanded": text("x") })),
        pushed,
    );
    assert_eq!(
        frames.take(page("a"), taken, &seq).len(),
        1,
        "sent at {taken:?}"
    );
    frames.push(
        frame("a", revision + 1, json!({ "expanded": text("y") })),
        taken,
    )
}

#[test]
fn a_frame_that_goes_late_keeps_the_next_slot_on_the_cadence() {
    let mut frames = Frames::default();
    send_then_next(&mut frames, 1, ms(0), ms(0));
    // Its slot was one interval on; it went 3 ms late, and the next slot doesn't move by them.
    let next = send_then_next(&mut frames, 3, ms(4), FRAME_INTERVAL + ms(3));
    assert_eq!(next, FRAME_INTERVAL * 2);
}

#[test]
fn coalesced_renders_go_in_one_slot_and_keep_the_cadence() {
    let mut frames = Frames::default();
    let seq = Sequence::default();
    send_then_next(&mut frames, 1, ms(0), ms(0));
    for (revision, at) in [(3, 5), (4, 9), (5, 15)] {
        frames.push(
            frame("a", revision, json!({ "expanded": text("z") })),
            ms(at),
        );
    }
    let sent = frames.take(page("a"), FRAME_INTERVAL + ms(1), &seq);
    assert_eq!(sent.iter().map(|f| f.revision).collect::<Vec<_>>(), [5]);
    let next = frames.push(frame("a", 6, json!({ "expanded": text("w") })), ms(20));
    assert_eq!(next, FRAME_INTERVAL * 2);
}

#[test]
fn after_an_idle_gap_the_next_slot_counts_from_when_the_frame_went() {
    let mut frames = Frames::default();
    frames.push(frame("a", 1, json!({ "expanded": text("x") })), ms(0));
    frames.take(page("a"), ms(0), &Sequence::default());
    // Nothing rendered for 100 ms: the frame goes at once and the cadence starts again from it.
    let next = send_then_next(&mut frames, 2, ms(100), ms(100));
    assert_eq!(next, ms(100) + FRAME_INTERVAL);
}

#[test]
fn a_frame_late_by_more_than_an_interval_does_not_burst_to_catch_up() {
    let mut frames = Frames::default();
    send_then_next(&mut frames, 1, ms(0), ms(0));
    // Its slot was one interval on; it went over an interval after it.
    let went = FRAME_INTERVAL * 2 + ms(1);
    let next = send_then_next(&mut frames, 3, ms(4), went);
    assert_eq!(next, went + FRAME_INTERVAL);
    // Just within an interval late, it still keeps the cadence.
    let mut frames = Frames::default();
    send_then_next(&mut frames, 1, ms(0), ms(0));
    let went = FRAME_INTERVAL * 2 - Duration::from_nanos(1);
    let next = send_then_next(&mut frames, 3, ms(4), went);
    assert_eq!(next, FRAME_INTERVAL * 2);
}

#[test]
fn back_to_back_frames_that_each_go_late_still_come_60_a_second() {
    let mut frames = Frames::default();
    let seq = Sequence::default();
    let late = Duration::from_micros(700);
    let mut now = ms(0);
    let mut sent = 0;
    for revision in 1..=120 {
        let due = frames.push(frame("a", revision, json!({ "expanded": text("x") })), now);
        // Each wake-up is late, and the next frame is rendered as soon as one goes.
        now = due + late;
        sent += frames.take(page("a"), now, &seq).len();
    }
    assert_eq!(sent, 120);
    // The first frame went late, which sets the cadence; the 119 after it add no lateness.
    assert_eq!(
        now,
        late + FRAME_INTERVAL * 119 + late,
        "no lateness adds up"
    );
}
