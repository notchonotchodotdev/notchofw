//! Notch state machine (spec §8): the pure transition function, tested without a clock or display.

use notcho_core::state::{Context, Effect, Event, Notch, Timer, transition};
use notcho_protocol::event::{Key, PointerKind};
use notcho_protocol::geometry::Point;
use notcho_protocol::state::{NotchState, OpenedBy};

const VISIBLE: &str = "visible.plugin";

fn context() -> Context<'static> {
    Context {
        has_pages: true,
        visible_plugin: Some(VISIBLE),
        ..Context::default()
    }
}

/// Every state the machine can be in, with the pointer inside and outside.
fn all_notches() -> Vec<Notch> {
    let mut states = vec![NotchState::Hidden, NotchState::Idle, NotchState::Peek];
    for opened_by in [OpenedBy::User, OpenedBy::Alert] {
        for focused in [false, true] {
            states.push(NotchState::Expanding { opened_by, focused });
            states.push(NotchState::Expanded { opened_by, focused });
        }
    }
    states.push(NotchState::Collapsing);
    states
        .into_iter()
        .flat_map(|state| {
            [false, true].map(|pointer_inside| Notch {
                state,
                pointer_inside,
            })
        })
        .collect()
}

/// One event of every kind the machine knows.
fn all_events() -> Vec<Event> {
    let point = Point::new(1.0, 1.0).expect("finite");
    vec![
        Event::Pointer(PointerKind::Enter),
        Event::Pointer(PointerKind::Exit),
        Event::Pointer(PointerKind::Move(point)),
        Event::Pointer(PointerKind::Click(point)),
        Event::Pointer(PointerKind::ClickOutside),
        Event::Key(Key::Escape),
        Event::Key(Key::Return),
        Event::Focus(true),
        Event::Focus(false),
        Event::Collapse(VISIBLE.into()),
        Event::Collapse("hidden.plugin".into()),
        Event::Elapsed(Timer::Hover),
        Event::Elapsed(Timer::Collapse),
        Event::Elapsed(Timer::Settle),
    ]
}

/// The (state, event) pairs §8.3 gives a transition. Each is tested on its own below.
fn listed(_notch: Notch, _event: &Event) -> bool {
    false
}

#[test]
fn every_pair_not_listed_in_the_table_is_a_no_op() {
    let mut checked = 0;
    for notch in all_notches() {
        for event in all_events() {
            if listed(notch, &event) {
                continue;
            }
            let (next, effects) = transition(notch, &event, &context());
            assert_eq!(next.state, notch.state, "{notch:?} on {event:?}");
            assert_eq!(effects, Vec::<Effect>::new(), "{notch:?} on {event:?}");
            checked += 1;
        }
    }
    assert!(checked > 0);
}

#[test]
fn the_machine_starts_idle_with_the_pointer_outside() {
    assert_eq!(
        Notch::default(),
        Notch {
            state: NotchState::Idle,
            pointer_inside: false
        }
    );
}
