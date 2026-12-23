//! Notch state machine (spec §8): the pure transition function, tested without a clock or display.

use notcho_core::state::{Context, Effect, Event, Notch, Timer, transition};
use std::time::Duration;

use notcho_protocol::event::{Key, PointerKind};
use notcho_protocol::frame::{Animation, Spring};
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
fn listed(notch: Notch, event: &Event) -> bool {
    use NotchState::{Idle, Peek};
    matches!(
        (notch.state, event),
        (Idle, Event::Pointer(PointerKind::Enter))
            | (
                Peek,
                Event::Pointer(PointerKind::Exit | PointerKind::Click(_))
            )
            | (Peek, Event::Elapsed(Timer::Hover))
    )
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

// ---- Hover: Idle <-> Peek (T-402) ---------------------------------------------------------------

fn at(state: NotchState, pointer_inside: bool) -> Notch {
    Notch {
        state,
        pointer_inside,
    }
}

fn spring() -> Effect {
    Effect::Present(Animation::Spring(Spring::default()))
}

fn click() -> Event {
    Event::Pointer(PointerKind::Click(Point::new(1.0, 1.0).expect("finite")))
}

const USER_HOVER: NotchState = NotchState::Expanding {
    opened_by: OpenedBy::User,
    focused: false,
};

const USER_CLICK: NotchState = NotchState::Expanding {
    opened_by: OpenedBy::User,
    focused: true,
};

#[test]
fn entering_the_notch_peeks_and_starts_the_hover_delay() {
    let context = Context {
        hover_delay: Duration::from_millis(90),
        ..context()
    };
    let (next, effects) = transition(
        at(NotchState::Idle, false),
        &Event::Pointer(PointerKind::Enter),
        &context,
    );
    assert_eq!(next, at(NotchState::Peek, true));
    assert_eq!(
        effects,
        [
            Effect::Start(Timer::Hover, Duration::from_millis(90)),
            spring()
        ]
    );
}

#[test]
fn leaving_a_peek_goes_back_to_idle_and_cancels_the_hover_delay() {
    let (next, effects) = transition(
        at(NotchState::Peek, true),
        &Event::Pointer(PointerKind::Exit),
        &context(),
    );
    assert_eq!(next, at(NotchState::Idle, false));
    assert_eq!(effects, [Effect::Cancel(Timer::Hover), spring()]);
}

#[test]
fn the_hover_delay_expands_without_taking_focus() {
    let (next, effects) = transition(
        at(NotchState::Peek, true),
        &Event::Elapsed(Timer::Hover),
        &context(),
    );
    assert_eq!(next, at(USER_HOVER, true));
    assert!(effects.contains(&spring()), "{effects:?}");
}

#[test]
fn a_click_during_peek_before_the_delay_expands_with_focus_and_cancels_the_delay() {
    let (next, effects) = transition(at(NotchState::Peek, true), &click(), &context());
    assert_eq!(next, at(USER_CLICK, true));
    assert_eq!(effects.first(), Some(&Effect::Cancel(Timer::Hover)));
    assert!(effects.contains(&spring()), "{effects:?}");
}

#[test]
fn without_pages_the_notch_stays_in_peek() {
    let context = Context {
        has_pages: false,
        ..context()
    };
    for event in [Event::Elapsed(Timer::Hover), click()] {
        let (next, effects) = transition(at(NotchState::Peek, true), &event, &context);
        assert_eq!(next, at(NotchState::Peek, true), "{event:?}");
        assert_eq!(effects, [], "{event:?}");
    }
}

#[test]
fn reduce_motion_cross_fades_instead_of_springing() {
    let context = Context {
        reduce_motion: true,
        ..context()
    };
    let (_, effects) = transition(
        at(NotchState::Idle, false),
        &Event::Pointer(PointerKind::Enter),
        &context,
    );
    assert!(
        effects.contains(&Effect::Present(Animation::CrossFade)),
        "{effects:?}"
    );
}
