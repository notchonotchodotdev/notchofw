//! Visibility (spec §9.5): a slot's component is mounted only while the slot is visible, and
//! `onExpand` / `onCollapse` follow the visible page.

use notcho_core::presentation::{Lifecycle, Visible, lifecycle};
use notcho_protocol::state::{NotchState, OpenedBy};
use notcho_protocol::tree::Slot;

use Lifecycle::{Collapse, Expand, Mount, Unmount};

const EXPANDED: NotchState = NotchState::Expanded {
    opened_by: OpenedBy::User,
    focused: false,
};
const ALERT: NotchState = NotchState::Expanded {
    opened_by: OpenedBy::Alert,
    focused: false,
};

fn mount(id: &str, slot: Slot) -> Lifecycle {
    Mount(id.into(), slot)
}

fn unmount(id: &str, slot: Slot) -> Lifecycle {
    Unmount(id.into(), slot)
}

fn compact_mounts(id: &str) -> Vec<Lifecycle> {
    vec![
        mount(id, Slot::CompactLeading),
        mount(id, Slot::CompactTrailing),
    ]
}

fn compact_unmounts(id: &str) -> Vec<Lifecycle> {
    vec![
        unmount(id, Slot::CompactLeading),
        unmount(id, Slot::CompactTrailing),
    ]
}

#[test]
fn at_rest_only_the_compact_owners_compact_slots_are_visible() {
    for state in [NotchState::Idle, NotchState::Peek] {
        assert_eq!(
            Visible::of(state, Some("owner"), Some("page")),
            Visible {
                compact: Some("owner"),
                page: None,
            },
            "{state:?}"
        );
    }
}

#[test]
fn with_the_panel_out_only_the_visible_page_is_visible() {
    for state in [
        NotchState::Expanding {
            opened_by: OpenedBy::User,
            focused: true,
        },
        EXPANDED,
        NotchState::Collapsing,
    ] {
        assert_eq!(
            Visible::of(state, Some("owner"), Some("page")),
            Visible {
                compact: None,
                page: Some("page"),
            },
            "{state:?}"
        );
    }
}

#[test]
fn hidden_shows_nothing() {
    assert_eq!(
        Visible::of(NotchState::Hidden, Some("owner"), Some("page")),
        Visible::default()
    );
}

#[test]
fn nothing_changes_when_nothing_visible_changes() {
    let visible = Visible::of(EXPANDED, Some("owner"), Some("page"));
    assert_eq!(lifecycle(visible, visible), Vec::new());
}

#[test]
fn a_new_compact_owner_mounts_its_compact_slots() {
    let before = Visible::of(NotchState::Idle, None, None);
    let after = Visible::of(NotchState::Idle, Some("a"), None);
    assert_eq!(lifecycle(before, after), compact_mounts("a"));
}

#[test]
fn a_compact_owner_change_unmounts_the_old_owners_compact_slots_first() {
    let before = Visible::of(NotchState::Idle, Some("old"), None);
    let after = Visible::of(NotchState::Idle, Some("new"), None);
    let mut expected = compact_unmounts("old");
    expected.extend(compact_mounts("new"));
    assert_eq!(lifecycle(before, after), expected);
}

#[test]
fn expanding_swaps_the_compact_slots_for_the_page_and_fires_on_expand() {
    let before = Visible::of(NotchState::Peek, Some("a"), None);
    let after = Visible::of(EXPANDED, Some("a"), Some("a"));
    let mut expected = compact_unmounts("a");
    expected.extend([mount("a", Slot::Expanded), Expand("a".into())]);
    assert_eq!(lifecycle(before, after), expected);
}

#[test]
fn settling_from_collapsing_fires_on_collapse_and_remounts_the_compact_slots() {
    let before = Visible::of(NotchState::Collapsing, Some("a"), Some("b"));
    let after = Visible::of(NotchState::Idle, Some("a"), Some("b"));
    let mut expected = vec![Collapse("b".into()), unmount("b", Slot::Expanded)];
    expected.extend(compact_mounts("a"));
    assert_eq!(lifecycle(before, after), expected);
}

#[test]
fn switching_pages_collapses_the_old_page_before_expanding_the_new_one() {
    let before = Visible::of(EXPANDED, None, Some("a"));
    let after = Visible::of(EXPANDED, None, Some("b"));
    assert_eq!(
        lifecycle(before, after),
        vec![
            Collapse("a".into()),
            unmount("a", Slot::Expanded),
            mount("b", Slot::Expanded),
            Expand("b".into()),
        ]
    );
}

#[test]
fn collapsing_with_the_alert_page_visible_collapses_the_alerting_plugin() {
    let before = Visible::of(ALERT, Some("owner"), Some("alerter"));
    let after = Visible::of(NotchState::Idle, Some("owner"), Some("alerter"));
    let mut expected = vec![
        Collapse("alerter".into()),
        unmount("alerter", Slot::Expanded),
    ];
    expected.extend(compact_mounts("owner"));
    assert_eq!(lifecycle(before, after), expected);
}

#[test]
fn sleeping_unmounts_everything_and_waking_mounts_it_again() {
    let awake = Visible::of(NotchState::Idle, Some("a"), None);
    let asleep = Visible::of(NotchState::Hidden, Some("a"), None);
    assert_eq!(lifecycle(awake, asleep), compact_unmounts("a"));
    assert_eq!(lifecycle(asleep, awake), compact_mounts("a"));
}

#[test]
fn an_open_panel_without_a_page_mounts_nothing() {
    let before = Visible::of(NotchState::Idle, None, None);
    let after = Visible::of(EXPANDED, None, None);
    assert_eq!(lifecycle(before, after), Vec::new());
}
