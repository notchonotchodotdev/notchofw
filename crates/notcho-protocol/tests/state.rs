//! Notch states (spec §8.1): the internal machine states and what plugins see.

use notcho_protocol::state::{NotchState, OpenedBy, PublicState};

#[test]
fn every_internal_state_maps_to_exactly_one_public_state() {
    use NotchState::*;
    use PublicState as P;
    let mut cases = vec![
        (Hidden, P::Hidden),
        (Idle, P::Compact),
        (Peek, P::Peek),
        (Collapsing, P::Compact),
    ];
    for opened_by in [OpenedBy::User, OpenedBy::Alert] {
        for focused in [false, true] {
            cases.push((Expanding { opened_by, focused }, P::Expanded));
            cases.push((Expanded { opened_by, focused }, P::Expanded));
        }
    }
    for (state, public) in cases {
        assert_eq!(state.public(), public, "{state:?}");
    }
}

#[test]
fn public_states_use_the_names_plugins_see() {
    let names: Vec<_> = [
        PublicState::Hidden,
        PublicState::Compact,
        PublicState::Peek,
        PublicState::Expanded,
    ]
    .iter()
    .map(|s| serde_json::to_string(s).unwrap())
    .collect();
    assert_eq!(
        names,
        [r#""hidden""#, r#""compact""#, r#""peek""#, r#""expanded""#]
    );
}

#[test]
fn opened_by_uses_the_names_plugins_see() {
    assert_eq!(serde_json::to_string(&OpenedBy::User).unwrap(), r#""user""#);
    assert_eq!(
        serde_json::to_string(&OpenedBy::Alert).unwrap(),
        r#""alert""#
    );
}
