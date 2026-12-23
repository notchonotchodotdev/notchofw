//! Frames the core sends to hosts (spec §5.3, §8, §10.1): sequence numbers, springs and render
//! frames.

use notcho_protocol::frame::{MAX_FRAME_BYTES, RenderFrame, Seq, Spring};
use notcho_protocol::tree::{Mode, Slot};
use serde_json::{Value, json};

// ---- Sequence numbers ---------------------------------------------------------------------------

#[test]
fn sequence_numbers_start_at_zero_and_count_up() {
    let first = Seq::default();
    assert_eq!(first.get(), 0);
    assert_eq!(first.next().get(), 1);
    assert_eq!(first.next().next().get(), 2);
}

#[test]
fn a_frame_is_newer_only_with_a_higher_number() {
    let (a, b) = (Seq::default(), Seq::default().next());
    assert!(b.is_newer_than(a));
    assert!(!a.is_newer_than(b));
    assert!(!a.is_newer_than(a), "a repeated frame is not newer");
}

#[test]
fn sequence_numbers_never_wrap() {
    // At a billion frames a second a u64 lasts 584 years, so the end is never reached in practice;
    // if it were, the number stays at the top rather than wrapping to 0 and looking older.
    let last = Seq::new(u64::MAX);
    assert_eq!(last.next(), last);
    assert!(last.is_newer_than(Seq::default()));
}

// ---- Springs ------------------------------------------------------------------------------------

#[test]
fn the_default_spring_is_the_spec_default() {
    let s = Spring::default();
    assert_eq!((s.response(), s.damping_fraction()), (0.38, 0.82));
}

#[test]
fn a_spring_is_clamped_to_the_allowed_range() {
    let cases = [
        ((0.5, 0.7), (0.5, 0.7)),
        ((0.1, 0.5), (0.1, 0.5)),
        ((1.0, 1.0), (1.0, 1.0)),
        ((0.0, 0.0), (0.1, 0.5)),
        ((5.0, 2.0), (1.0, 1.0)),
        ((f64::NAN, f64::NAN), (0.38, 0.82)),
        ((f64::INFINITY, f64::NEG_INFINITY), (0.38, 0.82)),
    ];
    for ((r, d), want) in cases {
        let s = Spring::new(r, d);
        assert_eq!((s.response(), s.damping_fraction()), want, "({r}, {d})");
    }
}

// ---- Render frames ------------------------------------------------------------------------------

fn parse(frame: &Value) -> Result<(RenderFrame, Vec<String>), notcho_protocol::tree::TreeError> {
    RenderFrame::parse(
        Seq::new(7),
        "dev.example.timer",
        &frame.to_string(),
        Mode::Dev,
    )
}

#[test]
fn a_render_frame_carries_its_slots() {
    let (frame, warnings) = parse(&json!({
        "revision": 3,
        "slots": {
            "compactLeading": { "type": "Text", "props": { "value": "5:00" } },
            "expanded": null,
        },
    }))
    .unwrap();
    assert!(warnings.is_empty());
    assert_eq!(frame.seq, Seq::new(7));
    assert_eq!(frame.plugin, "dev.example.timer");
    assert_eq!(frame.revision, 3);
    assert_eq!(
        frame.slots.keys().copied().collect::<Vec<_>>(),
        [Slot::CompactLeading, Slot::Expanded]
    );
    assert!(frame.slots[&Slot::CompactLeading].is_some());
    assert!(
        frame.slots[&Slot::Expanded].is_none(),
        "null empties the slot"
    );
}

#[test]
fn a_slot_left_out_is_left_alone() {
    let (frame, _) = parse(&json!({ "revision": 0, "slots": {} })).unwrap();
    assert!(frame.slots.is_empty());
}

#[test]
fn every_slot_is_validated_with_its_own_rules() {
    let e = parse(&json!({
        "revision": 1,
        "slots": { "compactTrailing": { "type": "Button", "props": { "label": "Go" } } },
    }))
    .unwrap_err();
    assert_eq!(e.path, "compactTrailing > Button[0]");
}

#[test]
fn warnings_from_every_slot_are_collected() {
    let (_, warnings) = parse(&json!({
        "revision": 1,
        "slots": {
            "compactLeading": { "type": "Chart" },
            "expanded": { "type": "Spacer", "glow": 1 },
        },
    }))
    .unwrap();
    assert_eq!(
        warnings,
        [
            "compactLeading > Chart[0]: unknown component `Chart` dropped",
            "expanded > Spacer[0]: unknown field `glow` dropped",
        ]
    );
}

#[test]
fn an_unknown_slot_or_field_is_dropped_with_a_warning() {
    let (frame, warnings) = parse(&json!({
        "revision": 1,
        "seq": 99,
        "slots": { "sidebar": { "type": "Spacer" } },
    }))
    .unwrap();
    assert!(frame.slots.is_empty());
    assert_eq!(frame.seq, Seq::new(7), "the core sets seq, not the plugin");
    assert_eq!(
        warnings,
        [
            "frame: unknown field `seq` dropped",
            "frame: unknown slot `sidebar` dropped"
        ]
    );
}

#[test]
fn a_malformed_frame_is_rejected() {
    let cases = [
        (json!([]), "object"),
        (json!({ "slots": {} }), "`revision`"),
        (json!({ "revision": -1, "slots": {} }), "`revision`"),
        (json!({ "revision": 1.5, "slots": {} }), "`revision`"),
        (json!({ "revision": 1 }), "`slots`"),
        (json!({ "revision": 1, "slots": [] }), "`slots`"),
    ];
    for (frame, message) in cases {
        let e = parse(&frame).unwrap_err();
        assert_eq!(e.path, "frame", "{frame}");
        assert!(e.message.contains(message), "{frame}: {e}");
    }
    let e = RenderFrame::parse(Seq::default(), "p", "{", Mode::Dev).unwrap_err();
    assert!(e.message.contains("JSON"), "{e}");
}

#[test]
fn the_whole_frame_is_limited_to_256_kb() {
    assert_eq!(MAX_FRAME_BYTES, 262_144);
    let base = json!({ "revision": 1, "slots": {} }).to_string();
    let exact = format!("{base}{}", " ".repeat(MAX_FRAME_BYTES - base.len()));
    assert!(RenderFrame::parse(Seq::default(), "p", &exact, Mode::Dev).is_ok());
    let e = RenderFrame::parse(Seq::default(), "p", &format!("{exact} "), Mode::Dev).unwrap_err();
    assert_eq!(e.path, "frame");
    assert!(e.message.contains("262144 bytes"), "{e}");
}

// ---- sequencing (§5.1 rule 4) -------------------------------------------------------------------

mod sequencing {
    use std::collections::BTreeMap;

    use notcho_protocol::bridge::NotchAppearance;
    use notcho_protocol::frame::{
        Animation, FrameGate, RenderFrame, Seq, Sequencer, StateFrame, VisiblePlugins,
    };
    use notcho_protocol::geometry::{DisplayId, Rect};
    use notcho_protocol::state::NotchState;

    fn state(seq: u64, display: &str) -> StateFrame {
        StateFrame {
            seq: Seq::new(seq),
            state: NotchState::Idle,
            display: DisplayId::new(display).unwrap(),
            frame: Rect::new(0.0, 0.0, 10.0, 10.0).unwrap(),
            animation: Animation::None,
            appearance: NotchAppearance::default(),
            visible: VisiblePlugins::default(),
        }
    }

    fn render(seq: u64, plugin: &str) -> RenderFrame {
        RenderFrame {
            seq: Seq::new(seq),
            plugin: plugin.to_owned(),
            revision: 0,
            slots: BTreeMap::new(),
        }
    }

    #[test]
    fn the_sequencer_numbers_frames_from_one_upwards() {
        let mut seq = Sequencer::default();
        assert_eq!(
            [seq.stamp(), seq.stamp(), seq.stamp()],
            [Seq::new(1), Seq::new(2), Seq::new(3)]
        );
    }

    #[test]
    fn the_first_frame_of_each_stream_is_accepted_whatever_its_seq() {
        let mut gate = FrameGate::default();
        assert!(gate.accept_state(&state(0, "a")));
        assert!(gate.accept_state(&state(9, "b")));
        assert!(gate.accept_render(&render(5, "p")));
    }

    #[test]
    fn stale_and_duplicate_frames_are_dropped() {
        let mut gate = FrameGate::default();
        assert!(gate.accept_state(&state(5, "a")));
        assert!(!gate.accept_state(&state(5, "a")), "a duplicate");
        assert!(!gate.accept_state(&state(3, "a")), "out of order");
        assert!(gate.accept_state(&state(6, "a")));
        assert!(
            !gate.accept_state(&state(5, "a")),
            "older than the last applied"
        );

        assert!(gate.accept_render(&render(7, "p")));
        assert!(!gate.accept_render(&render(7, "p")));
        assert!(!gate.accept_render(&render(2, "p")));
        assert!(gate.accept_render(&render(8, "p")));
    }

    #[test]
    fn streams_are_independent() {
        // One counter numbers every frame, so another stream's newer frame must not hide this one.
        let mut gate = FrameGate::default();
        assert!(gate.accept_render(&render(10, "p")));
        assert!(gate.accept_render(&render(4, "q")), "another plugin");
        assert!(
            gate.accept_state(&state(3, "a")),
            "a state frame is its own stream"
        );
        assert!(gate.accept_state(&state(2, "b")), "another display");
    }
}
