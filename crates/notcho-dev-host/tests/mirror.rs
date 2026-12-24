//! The mirror (T-1204): frames pass through to the tab, and the latest of each stream is sent
//! again on `replay`, so a tab that (re)connects gets the current picture.

use std::collections::BTreeMap;
use std::sync::Arc;

use notcho_core::host::{HostCall, Presenter, RecordingHost};
use notcho_dev_host::mirror::Mirror;
use notcho_protocol::bridge::NotchAppearance;
use notcho_protocol::frame::{Animation, RenderFrame, Seq, StateFrame};
use notcho_protocol::geometry::{DisplayId, Rect};
use notcho_protocol::state::NotchState;
use notcho_protocol::tree::{self, Mode, Node, Slot};

fn state(seq: u64, display: &str, state: NotchState) -> StateFrame {
    StateFrame {
        seq: Seq::new(seq),
        state,
        display: DisplayId::new(display).unwrap(),
        frame: Rect::new(0.0, 0.0, 200.0, 32.0).unwrap(),
        animation: Animation::None,
        appearance: NotchAppearance::default(),
        visible: Default::default(),
    }
}

fn text(slot: Slot, value: &str) -> Option<Node> {
    let json = format!(r#"{{ "type": "Text", "props": {{ "value": "{value}" }} }}"#);
    tree::validate(slot, &json, Mode::Production).unwrap().root
}

fn render(seq: u64, plugin: &str, slots: Vec<(Slot, Option<Node>)>) -> RenderFrame {
    RenderFrame {
        seq: Seq::new(seq),
        plugin: plugin.to_owned(),
        revision: seq * 10,
        slots: slots.into_iter().collect(),
    }
}

fn mirror() -> (Arc<RecordingHost>, Mirror) {
    let tab = Arc::new(RecordingHost::new());
    (tab.clone(), Mirror::new(tab))
}

#[test]
fn frames_pass_through_as_they_come() {
    let (tab, mirror) = mirror();
    let (idle, frame) = (state(1, "a", NotchState::Idle), render(2, "p", vec![]));
    mirror.apply_state(idle.clone());
    mirror.render(frame.clone());
    assert_eq!(
        tab.calls(),
        [HostCall::ApplyState(idle), HostCall::Render(frame)]
    );
}

#[test]
fn nothing_is_replayed_before_a_frame() {
    let (tab, mirror) = mirror();
    mirror.replay();
    assert_eq!(tab.calls(), []);
}

#[test]
fn a_replay_sends_each_displays_latest_state_and_each_plugins_folded_trees() {
    let (tab, mirror) = mirror();
    mirror.apply_state(state(1, "a", NotchState::Idle));
    mirror.apply_state(state(3, "a", NotchState::Peek));
    mirror.render(render(
        2,
        "p",
        vec![
            (Slot::Expanded, text(Slot::Expanded, "old")),
            (Slot::CompactLeading, text(Slot::CompactLeading, "kept")),
        ],
    ));
    // A slot left out is kept; a null one empties it, and stays null so a fresh tab empties it too.
    mirror.render(render(
        4,
        "p",
        vec![
            (Slot::Expanded, text(Slot::Expanded, "new")),
            (Slot::CompactTrailing, None),
        ],
    ));
    mirror.render(render(5, "q", vec![(Slot::Expanded, None)]));
    let before = tab.calls().len();

    mirror.replay();

    let replayed = &tab.calls()[before..];
    assert!(replayed.contains(&HostCall::ApplyState(state(3, "a", NotchState::Peek))));
    let folded = RenderFrame {
        seq: Seq::new(4),
        plugin: "p".to_owned(),
        revision: 40,
        slots: BTreeMap::from([
            (Slot::Expanded, text(Slot::Expanded, "new")),
            (Slot::CompactLeading, text(Slot::CompactLeading, "kept")),
            (Slot::CompactTrailing, None),
        ]),
    };
    assert!(replayed.contains(&HostCall::Render(folded)));
    assert!(replayed.contains(&HostCall::Render(render(
        5,
        "q",
        vec![(Slot::Expanded, None)]
    ))));
    assert_eq!(replayed.len(), 3);
}

#[test]
fn each_display_keeps_its_own_state() {
    let (tab, mirror) = mirror();
    mirror.apply_state(state(1, "a", NotchState::Idle));
    mirror.apply_state(state(2, "b", NotchState::Hidden));
    let before = tab.calls().len();
    mirror.replay();
    let replayed = &tab.calls()[before..];
    assert_eq!(replayed.len(), 2);
    assert!(replayed.contains(&HostCall::ApplyState(state(1, "a", NotchState::Idle))));
    assert!(replayed.contains(&HostCall::ApplyState(state(2, "b", NotchState::Hidden))));
}

#[test]
fn a_replay_after_an_unload_leaves_out_the_unloaded_plugins_trees() {
    let (tab, mirror) = mirror();
    let kept = render(2, "kept", vec![(Slot::Expanded, text(Slot::Expanded, "k"))]);
    mirror.apply_state(state(1, "a", NotchState::Idle));
    mirror.render(kept.clone());
    mirror.render(render(
        3,
        "gone",
        vec![(Slot::Expanded, text(Slot::Expanded, "g"))],
    ));
    mirror.keep_plugins(|plugin| plugin == "kept");
    let before = tab.calls().len();
    assert_eq!(before, 3, "forgetting sends nothing");

    mirror.replay();

    assert_eq!(
        tab.calls()[before..],
        [
            HostCall::ApplyState(state(1, "a", NotchState::Idle)),
            HostCall::Render(kept)
        ]
    );
}

#[test]
fn a_plugin_loaded_again_after_its_unload_starts_from_its_new_frames() {
    let (tab, mirror) = mirror();
    mirror.render(render(
        1,
        "p",
        vec![(Slot::Expanded, text(Slot::Expanded, "old"))],
    ));
    mirror.keep_plugins(|_| false);
    let fresh = render(
        2,
        "p",
        vec![(Slot::CompactLeading, text(Slot::CompactLeading, "new"))],
    );
    mirror.render(fresh.clone());
    let before = tab.calls().len();
    mirror.replay();
    assert_eq!(tab.calls()[before..], [HostCall::Render(fresh)]);
}

#[test]
fn images_pass_through_and_are_not_replayed() {
    let (tab, mirror) = mirror();
    let image = notcho_core::host::Image {
        width: 1,
        height: 1,
        rgba: vec![0; 4].into(),
    };
    mirror.image(
        "p".to_owned(),
        "https://a.example/x.png".to_owned(),
        image.clone(),
    );
    mirror.replay();
    assert_eq!(
        tab.calls(),
        [HostCall::Image {
            plugin: "p".to_owned(),
            src: "https://a.example/x.png".to_owned(),
            image,
        }]
    );
}

#[test]
fn forgotten_images_pass_through() {
    let (tab, mirror) = mirror();
    mirror.forget_images("p".to_owned());
    assert_eq!(tab.calls(), [HostCall::ForgetImages("p".to_owned())]);
}
