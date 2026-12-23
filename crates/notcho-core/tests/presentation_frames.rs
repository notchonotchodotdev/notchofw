//! Render frames (spec §10.1, §10.2, §9.5): at most 60 frames a second per plugin, coalesced to
//! the latest, carrying only the slots that are visible when they go.

use std::time::Duration;

use notcho_core::presentation::{FRAME_INTERVAL, Frames, Visible};
use notcho_protocol::frame::{RenderFrame, Seq, Sequencer};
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
    let sent = frames.take(compact("a"), ms(5), &mut Sequencer::default());
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].plugin, "a");
    assert_eq!(sent[0].revision, 1);
    assert_eq!(slots(&sent[0]), [Slot::CompactLeading]);
}

#[test]
fn the_core_stamps_each_frame_as_it_goes() {
    let mut frames = Frames::default();
    let mut seq = Sequencer::default();
    seq.stamp();
    frames.push(frame("a", 1, json!({ "compactLeading": text("a") })), ms(0));
    frames.push(frame("b", 1, json!({ "compactLeading": text("b") })), ms(0));
    let visible = Visible {
        compact: Some("a"),
        page: Some("b"),
    };
    let sent = frames.take(visible, ms(0), &mut seq);
    let seqs: Vec<u64> = sent.iter().map(|f| f.seq.get()).collect();
    assert_eq!(seqs.len(), 1, "b's compact slot isn't visible: {sent:?}");
    assert_eq!(seqs, [2]);
}

#[test]
fn a_frame_within_the_interval_waits_until_it_ends() {
    let mut frames = Frames::default();
    let mut seq = Sequencer::default();
    frames.push(frame("a", 1, json!({ "compactLeading": text("1") })), ms(0));
    frames.take(compact("a"), ms(0), &mut seq);
    let due = frames.push(frame("a", 2, json!({ "compactLeading": text("2") })), ms(4));
    assert_eq!(due, FRAME_INTERVAL);
    assert!(frames.take(compact("a"), ms(16), &mut seq).is_empty());
    let sent = frames.take(compact("a"), FRAME_INTERVAL, &mut seq);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].revision, 2);
    assert!(
        frames
            .take(compact("a"), FRAME_INTERVAL * 3, &mut seq)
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
    let mut seq = Sequencer::default();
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
            for f in frames.take(page("a"), now, &mut seq) {
                assert_eq!(f.revision, pushed, "the latest frame goes, at {now:?}");
                sent.push((now, f.revision));
            }
        }
    }
    assert!(
        sent.windows(2).all(|w| w[1].0 - w[0].0 >= FRAME_INTERVAL),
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
    let mut seq = Sequencer::default();
    frames.push(frame("a", 1, json!({ "compactLeading": text("x") })), ms(0));
    frames.take(compact("a"), ms(0), &mut seq);
    frames.push(
        frame(
            "a",
            2,
            json!({ "compactLeading": text("old"), "compactTrailing": text("t") }),
        ),
        ms(1),
    );
    frames.push(frame("a", 3, json!({ "compactLeading": null })), ms(2));
    let sent = frames.take(compact("a"), FRAME_INTERVAL, &mut seq);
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
    let mut seq = Sequencer::default();
    frames.push(
        frame(
            "a",
            1,
            json!({ "compactLeading": text("l"), "compactTrailing": text("t"), "expanded": text("e") }),
        ),
        ms(0),
    );
    let sent = frames.take(page("a"), ms(0), &mut seq);
    assert_eq!(slots(&sent[0]), [Slot::Expanded]);

    frames.push(
        frame("a", 2, json!({ "expanded": text("e") })),
        FRAME_INTERVAL,
    );
    let sent = frames.take(compact("a"), FRAME_INTERVAL, &mut seq);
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
    let sent = frames.take(Visible::default(), ms(0), &mut Sequencer::default());
    assert!(sent.is_empty());
}

#[test]
fn a_dropped_frame_does_not_hold_back_the_next() {
    let mut frames = Frames::default();
    let mut seq = Sequencer::default();
    frames.push(frame("a", 1, json!({ "expanded": text("e") })), ms(0));
    assert!(frames.take(compact("a"), ms(0), &mut seq).is_empty());
    let due = frames.push(frame("a", 2, json!({ "compactLeading": text("l") })), ms(1));
    assert_eq!(
        due,
        ms(1),
        "nothing went, so nothing counts against the rate"
    );
    assert_eq!(frames.take(compact("a"), ms(1), &mut seq).len(), 1);
}

#[test]
fn an_owner_change_mid_frame_sends_what_is_visible_when_the_frame_goes() {
    let mut frames = Frames::default();
    let mut seq = Sequencer::default();
    frames.push(frame("a", 1, json!({ "compactLeading": text("a") })), ms(0));
    frames.push(frame("b", 1, json!({ "compactLeading": text("b") })), ms(0));
    frames.take(compact("a"), ms(0), &mut seq);
    frames.push(
        frame("a", 2, json!({ "compactLeading": text("a2") })),
        ms(1),
    );
    frames.push(
        frame("b", 2, json!({ "compactLeading": text("b2") })),
        ms(1),
    );
    // b took the compact slots before the frames went.
    let sent = frames.take(compact("b"), FRAME_INTERVAL, &mut seq);
    let plugins: Vec<(&str, u64)> = sent
        .iter()
        .map(|f| (f.plugin.as_str(), f.revision))
        .collect();
    assert_eq!(plugins, [("b", 2)], "a's frame is dropped, b's goes");
}

#[test]
fn each_plugin_has_its_own_interval() {
    let mut frames = Frames::default();
    let mut seq = Sequencer::default();
    let visible = Visible {
        compact: Some("a"),
        page: Some("b"),
    };
    frames.push(frame("a", 1, json!({ "compactLeading": text("a") })), ms(0));
    frames.take(visible, ms(0), &mut seq);
    assert_eq!(
        frames.push(frame("b", 1, json!({ "expanded": text("b") })), ms(1)),
        ms(1)
    );
    let sent = frames.take(visible, ms(1), &mut seq);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].plugin, "b");
}
