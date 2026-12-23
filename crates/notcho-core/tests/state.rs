//! Notch state machine (spec §8): the pure transition function, tested without a clock or display.

use notcho_core::state::{Context, Effect, Event, Notch, Timer, settle_time, transition};
use std::sync::LazyLock;
use std::time::Duration;

use notcho_protocol::event::{Key, PointerKind, SystemEvent};
use notcho_protocol::frame::{Animation, Spring};
use notcho_protocol::geometry::{DisplayId, Point};
use notcho_protocol::state::{NotchState, OpenedBy};

const VISIBLE: &str = "visible.plugin";

/// The display the notch is on.
static MAIN: LazyLock<DisplayId> = LazyLock::new(|| DisplayId::new("main").expect("not blank"));
static OTHER: LazyLock<DisplayId> = LazyLock::new(|| DisplayId::new("other").expect("not blank"));

fn context() -> Context<'static> {
    Context {
        has_pages: true,
        visible_plugin: Some(VISIBLE),
        display: Some(&MAIN),
        ..Context::default()
    }
}

/// Every state the machine can be in, with the pointer inside and outside, locked or not and in
/// full screen or not.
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
        .flat_map(|state| [false, true].map(|pointer_inside| at(state, pointer_inside)))
        .flat_map(|notch| {
            [(false, false), (true, false), (false, true), (true, true)].map(
                |(locked, full_screen)| Notch {
                    locked,
                    full_screen,
                    ..notch
                },
            )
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
        Event::Hotkey,
        Event::Alert(Duration::from_secs(4)),
        Event::Elapsed(Timer::Alert),
        Event::PluginGone(VISIBLE.into()),
        Event::PluginGone("hidden.plugin".into()),
        Event::System(SystemEvent::WillSleep),
        Event::System(SystemEvent::DidWake),
        Event::System(SystemEvent::ScreenLocked),
        Event::System(SystemEvent::ScreenUnlocked),
        Event::System(SystemEvent::ClockChanged),
        full_screen(&MAIN, true),
        full_screen(&MAIN, false),
        full_screen(&OTHER, true),
        full_screen(&OTHER, false),
    ]
}

fn full_screen(display: &DisplayId, on: bool) -> Event {
    Event::System(SystemEvent::FullScreenChanged {
        display: display.clone(),
        on,
    })
}

/// The (state, event) pairs §8.3 gives a transition. Each is tested on its own below.
fn listed(notch: Notch, event: &Event) -> bool {
    use NotchState::{Collapsing, Expanded, Expanding, Hidden, Idle, Peek};
    matches!(
        (notch.state, event),
        (Idle | Collapsing, Event::Pointer(PointerKind::Enter))
            | (
                Peek,
                Event::Pointer(PointerKind::Exit | PointerKind::Click(_))
            )
            | (Peek, Event::Elapsed(Timer::Hover))
            | (Expanding { .. } | Collapsing, Event::Elapsed(Timer::Settle))
            | (
                Expanding { .. } | Expanded { .. },
                Event::Pointer(PointerKind::ClickOutside)
            )
            | (
                Expanded {
                    opened_by: OpenedBy::User,
                    focused: false
                },
                Event::Pointer(PointerKind::Exit)
            )
            | (
                Expanded { .. },
                Event::Pointer(PointerKind::Enter) | Event::Elapsed(Timer::Collapse)
            )
            | (
                Expanding { focused: true, .. } | Expanded { focused: true, .. },
                Event::Key(Key::Escape) | Event::Focus(false)
            )
            | (
                Expanding { focused: false, .. } | Expanded { focused: false, .. },
                Event::Focus(true)
            )
            | (_, Event::Hotkey)
            | (
                Peek | Expanding { .. } | Expanded { .. } | Collapsing,
                Event::System(SystemEvent::WillSleep)
            )
            | (
                Idle | Peek | Expanding { .. } | Expanded { .. } | Collapsing,
                Event::System(SystemEvent::ScreenLocked)
            )
            | (
                Hidden,
                Event::System(SystemEvent::DidWake | SystemEvent::ScreenUnlocked)
            )
            | (
                Expanding {
                    opened_by: OpenedBy::Alert,
                    ..
                } | Expanded {
                    opened_by: OpenedBy::Alert,
                    ..
                },
                Event::Elapsed(Timer::Alert)
            )
    ) || matches!(
        (notch.state, notch.pointer_inside, event),
        (Idle, false, Event::Alert(_))
    ) || matches!(
        (notch.state, event),
        (Expanding { .. } | Expanded { .. }, Event::Collapse(plugin)) if plugin == VISIBLE
    ) || matches!(
        (notch.state, event),
        (_, Event::System(SystemEvent::FullScreenChanged { display, .. })) if *display == *MAIN
    ) || matches!(
        (notch.state, event),
        (
            Expanding { opened_by: OpenedBy::Alert, .. } | Expanded { opened_by: OpenedBy::Alert, .. },
            Event::PluginGone(plugin)
        ) if plugin == VISIBLE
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
            pointer_inside: false,
            locked: false,
            full_screen: false,
        }
    );
}

// ---- Hover: Idle <-> Peek (T-402) ---------------------------------------------------------------

fn at(state: NotchState, pointer_inside: bool) -> Notch {
    Notch {
        state,
        pointer_inside,
        ..Notch::default()
    }
}

fn spring() -> Effect {
    Effect::Present(Animation::Spring(Spring::default()))
}

/// Starts `AnimationSettled` for the default spring.
fn settle() -> Effect {
    let spring = Spring::default();
    Effect::Start(
        Timer::Settle,
        settle_time(spring.response(), spring.damping_fraction()),
    )
}

/// What every collapse trigger does.
fn collapse() -> [Effect; 4] {
    [
        Effect::Cancel(Timer::Collapse),
        Effect::Cancel(Timer::Alert),
        settle(),
        spring(),
    ]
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
    assert_eq!(effects, [settle(), spring()]);
}

#[test]
fn a_click_during_peek_before_the_delay_expands_with_focus_and_cancels_the_delay() {
    let (next, effects) = transition(at(NotchState::Peek, true), &click(), &context());
    assert_eq!(next, at(USER_CLICK, true));
    assert_eq!(effects, [Effect::Cancel(Timer::Hover), settle(), spring()]);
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

// ---- Expanding and Collapsing (T-403) -----------------------------------------------------------

fn all_expanding() -> Vec<(OpenedBy, bool)> {
    [OpenedBy::User, OpenedBy::Alert]
        .into_iter()
        .flat_map(|opened_by| [(opened_by, false), (opened_by, true)])
        .collect()
}

#[test]
fn expanding_settles_into_expanded_as_it_was_opened() {
    for (opened_by, focused) in all_expanding() {
        let (next, effects) = transition(
            at(NotchState::Expanding { opened_by, focused }, true),
            &Event::Elapsed(Timer::Settle),
            &context(),
        );
        assert_eq!(next, at(NotchState::Expanded { opened_by, focused }, true));
        assert_eq!(effects, [Effect::Present(Animation::None)]);
    }
}

#[test]
fn collapsing_settles_into_idle() {
    let (next, effects) = transition(
        at(NotchState::Collapsing, false),
        &Event::Elapsed(Timer::Settle),
        &context(),
    );
    assert_eq!(next, at(NotchState::Idle, false));
    assert_eq!(effects, [Effect::Present(Animation::None)]);
}

#[test]
fn a_click_outside_collapses_while_expanding_or_expanded() {
    for (opened_by, focused) in all_expanding() {
        for state in [
            NotchState::Expanding { opened_by, focused },
            NotchState::Expanded { opened_by, focused },
        ] {
            let (next, effects) = transition(
                at(state, false),
                &Event::Pointer(PointerKind::ClickOutside),
                &context(),
            );
            assert_eq!(next, at(NotchState::Collapsing, false), "{state:?}");
            assert_eq!(effects, collapse(), "{state:?}");
        }
    }
}

#[test]
fn entering_while_collapsing_reverses_into_a_user_expansion() {
    let (next, effects) = transition(
        at(NotchState::Collapsing, false),
        &Event::Pointer(PointerKind::Enter),
        &context(),
    );
    assert_eq!(next, at(USER_HOVER, true));
    assert_eq!(effects, [settle(), spring()]);
}

#[test]
fn reduce_motion_settles_after_a_150_ms_fade() {
    let context = Context {
        reduce_motion: true,
        ..context()
    };
    let (_, effects) = transition(at(NotchState::Peek, true), &click(), &context);
    assert_eq!(
        effects,
        [
            Effect::Cancel(Timer::Hover),
            Effect::Start(Timer::Settle, Duration::from_millis(150)),
            Effect::Present(Animation::CrossFade),
        ]
    );
}

#[test]
fn the_settle_time_follows_the_configured_spring() {
    let spring = Spring::new(0.9, 0.6);
    let context = Context {
        spring,
        ..context()
    };
    let (_, effects) = transition(at(NotchState::Peek, true), &click(), &context);
    assert!(
        effects.contains(&Effect::Start(Timer::Settle, settle_time(0.9, 0.6))),
        "{effects:?}"
    );
}

// ---- Collapse rules (T-404) ---------------------------------------------------------------------

const HOVERED: NotchState = NotchState::Expanded {
    opened_by: OpenedBy::User,
    focused: false,
};

const FOCUSED: NotchState = NotchState::Expanded {
    opened_by: OpenedBy::User,
    focused: true,
};

#[test]
fn leaving_an_unfocused_panel_starts_the_collapse_delay() {
    let context = Context {
        collapse_delay: Duration::from_millis(250),
        ..context()
    };
    let (next, effects) = transition(
        at(HOVERED, true),
        &Event::Pointer(PointerKind::Exit),
        &context,
    );
    assert_eq!(next, at(HOVERED, false));
    assert_eq!(
        effects,
        [Effect::Start(Timer::Collapse, Duration::from_millis(250))]
    );
}

#[test]
fn leaving_a_focused_panel_keeps_it_open() {
    let (next, effects) = transition(
        at(FOCUSED, true),
        &Event::Pointer(PointerKind::Exit),
        &context(),
    );
    assert_eq!(next, at(FOCUSED, false));
    assert_eq!(effects, []);
}

#[test]
fn returning_to_the_panel_cancels_the_collapse_delay() {
    let (next, effects) = transition(
        at(HOVERED, false),
        &Event::Pointer(PointerKind::Enter),
        &context(),
    );
    assert_eq!(next, at(HOVERED, true));
    assert_eq!(effects, [Effect::Cancel(Timer::Collapse)]);
}

#[test]
fn the_collapse_delay_collapses() {
    let (next, effects) = transition(
        at(HOVERED, false),
        &Event::Elapsed(Timer::Collapse),
        &context(),
    );
    assert_eq!(next, at(NotchState::Collapsing, false));
    assert_eq!(effects, collapse());
}

#[test]
fn a_panel_opened_by_hand_that_settles_with_the_pointer_outside_starts_the_collapse_delay() {
    let (next, effects) = transition(
        at(USER_HOVER, false),
        &Event::Elapsed(Timer::Settle),
        &context(),
    );
    assert_eq!(next, at(HOVERED, false));
    assert_eq!(
        effects,
        [
            Effect::Present(Animation::None),
            Effect::Start(Timer::Collapse, Duration::from_millis(400)),
        ]
    );
}

#[test]
fn a_focused_or_alert_panel_that_settles_with_the_pointer_outside_stays_open() {
    for state in [
        USER_CLICK,
        NotchState::Expanding {
            opened_by: OpenedBy::Alert,
            focused: false,
        },
    ] {
        let (_, effects) = transition(at(state, false), &Event::Elapsed(Timer::Settle), &context());
        assert_eq!(effects, [Effect::Present(Animation::None)], "{state:?}");
    }
}

#[test]
fn escape_collapses_only_a_focused_panel() {
    for state in [USER_CLICK, FOCUSED] {
        let (next, effects) = transition(at(state, true), &Event::Key(Key::Escape), &context());
        assert_eq!(next, at(NotchState::Collapsing, true), "{state:?}");
        assert_eq!(effects, collapse(), "{state:?}");
    }
    for state in [USER_HOVER, HOVERED] {
        let (next, effects) = transition(at(state, true), &Event::Key(Key::Escape), &context());
        assert_eq!(next, at(state, true), "{state:?}");
        assert_eq!(effects, [], "{state:?}");
    }
}

#[test]
fn losing_focus_collapses_even_with_the_pointer_inside() {
    for state in [USER_CLICK, FOCUSED] {
        let (next, effects) = transition(at(state, true), &Event::Focus(false), &context());
        assert_eq!(next, at(NotchState::Collapsing, true), "{state:?}");
        assert_eq!(effects, collapse(), "{state:?}");
    }
}

#[test]
fn gaining_focus_marks_the_panel_focused_and_stops_the_collapse_delay() {
    let (next, effects) = transition(at(HOVERED, false), &Event::Focus(true), &context());
    assert_eq!(next, at(FOCUSED, false));
    assert_eq!(
        effects,
        [
            Effect::Cancel(Timer::Collapse),
            Effect::Present(Animation::None)
        ]
    );
}

#[test]
fn gaining_focus_while_expanding_keeps_the_animation_going() {
    let (next, effects) = transition(at(USER_HOVER, true), &Event::Focus(true), &context());
    assert_eq!(next, at(USER_CLICK, true));
    assert_eq!(effects, [Effect::Cancel(Timer::Collapse), spring()]);
}

#[test]
fn focus_changes_nothing_outside_an_open_panel() {
    for state in [
        NotchState::Hidden,
        NotchState::Idle,
        NotchState::Peek,
        NotchState::Collapsing,
    ] {
        for focus in [true, false] {
            let (next, effects) = transition(at(state, true), &Event::Focus(focus), &context());
            assert_eq!(next, at(state, true), "{state:?} {focus}");
            assert_eq!(effects, [], "{state:?} {focus}");
        }
    }
}

#[test]
fn only_the_visible_plugin_can_collapse_the_panel() {
    for state in [USER_HOVER, HOVERED] {
        let (next, effects) = transition(
            at(state, true),
            &Event::Collapse(VISIBLE.into()),
            &context(),
        );
        assert_eq!(next, at(NotchState::Collapsing, true), "{state:?}");
        assert_eq!(effects, collapse(), "{state:?}");

        let (next, effects) = transition(
            at(state, true),
            &Event::Collapse("other".into()),
            &context(),
        );
        assert_eq!(next, at(state, true), "{state:?}");
        assert_eq!(effects, [], "{state:?}");
    }
    let nobody = Context {
        visible_plugin: None,
        ..context()
    };
    let (next, _) = transition(at(HOVERED, true), &Event::Collapse(VISIBLE.into()), &nobody);
    assert_eq!(next, at(HOVERED, true));
}

// ---- Hotkey (T-405) -----------------------------------------------------------------------------

#[test]
fn the_hotkey_expands_a_closed_notch_with_focus() {
    for state in [NotchState::Hidden, NotchState::Idle, NotchState::Collapsing] {
        let (next, effects) = transition(at(state, false), &Event::Hotkey, &context());
        assert_eq!(next, at(USER_CLICK, false), "{state:?}");
        assert_eq!(effects, [settle(), spring()], "{state:?}");
    }
}

#[test]
fn the_hotkey_during_peek_expands_with_focus_and_cancels_the_hover_delay() {
    let (next, effects) = transition(at(NotchState::Peek, true), &Event::Hotkey, &context());
    assert_eq!(next, at(USER_CLICK, true));
    assert_eq!(effects, [Effect::Cancel(Timer::Hover), settle(), spring()]);
}

#[test]
fn the_hotkey_toggles_an_open_panel_closed() {
    for (opened_by, focused) in all_expanding() {
        for state in [
            NotchState::Expanding { opened_by, focused },
            NotchState::Expanded { opened_by, focused },
        ] {
            let (next, effects) = transition(at(state, true), &Event::Hotkey, &context());
            assert_eq!(next, at(NotchState::Collapsing, true), "{state:?}");
            assert_eq!(effects, collapse(), "{state:?}");
        }
    }
}

#[test]
fn the_hotkey_without_pages_does_nothing() {
    let context = Context {
        has_pages: false,
        ..context()
    };
    for state in [
        NotchState::Hidden,
        NotchState::Idle,
        NotchState::Peek,
        NotchState::Collapsing,
    ] {
        let (next, effects) = transition(at(state, true), &Event::Hotkey, &context);
        assert_eq!(next, at(state, true), "{state:?}");
        assert_eq!(effects, [], "{state:?}");
    }
}

// ---- Alert-opened state (T-406) -----------------------------------------------------------------

const ALERTING: NotchState = NotchState::Expanding {
    opened_by: OpenedBy::Alert,
    focused: false,
};

const ALERT: NotchState = NotchState::Expanded {
    opened_by: OpenedBy::Alert,
    focused: false,
};

const FOUR_SECONDS: Duration = Duration::from_secs(4);

#[test]
fn a_granted_alert_expands_unfocused_and_starts_its_duration() {
    let (next, effects) = transition(
        at(NotchState::Idle, false),
        &Event::Alert(FOUR_SECONDS),
        &context(),
    );
    assert_eq!(next, at(ALERTING, false));
    assert_eq!(
        effects,
        [
            Effect::Start(Timer::Alert, FOUR_SECONDS),
            settle(),
            spring()
        ]
    );
}

#[test]
fn an_alert_with_the_pointer_over_the_notch_changes_nothing() {
    // The user's hover beats an alert (§9.4 rule 5), whether in Peek or collapsed under it.
    for state in [NotchState::Peek, NotchState::Idle] {
        let (next, effects) = transition(at(state, true), &Event::Alert(FOUR_SECONDS), &context());
        assert_eq!(next, at(state, true), "{state:?}");
        assert_eq!(effects, [], "{state:?}");
    }
}

#[test]
fn an_alert_panel_that_settles_with_the_pointer_outside_waits_for_its_duration() {
    let (next, effects) = transition(
        at(ALERTING, false),
        &Event::Elapsed(Timer::Settle),
        &context(),
    );
    assert_eq!(next, at(ALERT, false));
    assert_eq!(effects, [Effect::Present(Animation::None)]);
}

#[test]
fn the_pointer_leaving_an_alert_panel_does_not_start_the_collapse_delay() {
    let (next, effects) = transition(
        at(ALERT, true),
        &Event::Pointer(PointerKind::Exit),
        &context(),
    );
    assert_eq!(next, at(ALERT, false));
    assert_eq!(effects, []);
}

#[test]
fn the_alert_duration_with_the_pointer_outside_collapses() {
    for state in [ALERTING, ALERT] {
        let (next, effects) =
            transition(at(state, false), &Event::Elapsed(Timer::Alert), &context());
        assert_eq!(next, at(NotchState::Collapsing, false), "{state:?}");
        assert_eq!(effects, collapse(), "{state:?}");
    }
}

#[test]
fn the_alert_duration_with_the_pointer_inside_converts_to_a_user_panel() {
    let (next, effects) = transition(at(ALERT, true), &Event::Elapsed(Timer::Alert), &context());
    assert_eq!(next, at(HOVERED, true));
    assert_eq!(effects, [Effect::Present(Animation::None)]);

    let (next, effects) = transition(
        at(ALERTING, true),
        &Event::Elapsed(Timer::Alert),
        &context(),
    );
    assert_eq!(next, at(USER_HOVER, true));
    assert_eq!(effects, [spring()], "the running animation carries on");
}

#[test]
fn a_focused_alert_panel_converts_to_a_user_panel_when_its_duration_ends() {
    let focused_alert = NotchState::Expanded {
        opened_by: OpenedBy::Alert,
        focused: true,
    };
    let (next, _) = transition(
        at(focused_alert, false),
        &Event::Elapsed(Timer::Alert),
        &context(),
    );
    assert_eq!(next, at(FOCUSED, false));

    let focused_alerting = NotchState::Expanding {
        opened_by: OpenedBy::Alert,
        focused: true,
    };
    let (next, _) = transition(
        at(focused_alerting, false),
        &Event::Elapsed(Timer::Alert),
        &context(),
    );
    assert_eq!(next, at(USER_CLICK, false));
}

#[test]
fn the_pointer_leaving_after_the_conversion_starts_the_collapse_delay() {
    let (converted, _) = transition(at(ALERT, true), &Event::Elapsed(Timer::Alert), &context());
    let (next, effects) = transition(converted, &Event::Pointer(PointerKind::Exit), &context());
    assert_eq!(next, at(HOVERED, false));
    assert_eq!(
        effects,
        [Effect::Start(Timer::Collapse, Duration::from_millis(400))]
    );
}

#[test]
fn the_alert_plugin_going_away_mid_alert_collapses() {
    for state in [ALERTING, ALERT] {
        let (next, effects) = transition(
            at(state, false),
            &Event::PluginGone(VISIBLE.into()),
            &context(),
        );
        assert_eq!(next, at(NotchState::Collapsing, false), "{state:?}");
        assert_eq!(effects, collapse(), "{state:?}");
    }
}

// ---- Visible plugin crashes (T-409) -------------------------------------------------------------

/// The context once the visible plugin has gone, with no page left.
fn last_page_gone() -> Context<'static> {
    Context {
        has_pages: false,
        ..context()
    }
}

/// Every user-opened panel, focused or not, still animating or settled.
fn user_panels() -> Vec<NotchState> {
    [false, true]
        .into_iter()
        .flat_map(|focused| {
            let opened_by = OpenedBy::User;
            [
                NotchState::Expanding { opened_by, focused },
                NotchState::Expanded { opened_by, focused },
            ]
        })
        .collect()
}

#[test]
fn the_visible_plugin_going_away_keeps_a_user_panel_open_on_the_next_page() {
    for state in user_panels() {
        for pointer_inside in [false, true] {
            let (next, effects) = transition(
                at(state, pointer_inside),
                &Event::PluginGone(VISIBLE.into()),
                &context(),
            );
            assert_eq!(next, at(state, pointer_inside), "{state:?}");
            assert_eq!(effects, [], "{state:?}");
        }
    }
}

#[test]
fn the_last_page_going_away_collapses_a_user_panel() {
    for state in user_panels() {
        let (next, effects) = transition(
            at(state, true),
            &Event::PluginGone(VISIBLE.into()),
            &last_page_gone(),
        );
        assert_eq!(next, at(NotchState::Collapsing, true), "{state:?}");
        assert_eq!(effects, collapse(), "{state:?}");
    }
}

#[test]
fn the_alert_plugin_going_away_collapses_even_with_pages_left_or_none() {
    for context in [context(), last_page_gone()] {
        let (next, effects) = transition(
            at(ALERT, true),
            &Event::PluginGone(VISIBLE.into()),
            &context,
        );
        assert_eq!(next, at(NotchState::Collapsing, true));
        assert_eq!(effects, collapse());
    }
}

/// A compact owner that isn't the visible page: the presentation manager clears its compact slots
/// (§9.3); the machine's state doesn't depend on who owns them.
#[test]
fn a_compact_owner_that_is_not_visible_going_away_changes_nothing() {
    for state in [NotchState::Idle, NotchState::Peek, HOVERED, FOCUSED] {
        for context in [context(), last_page_gone()] {
            let (next, effects) = transition(
                at(state, true),
                &Event::PluginGone("compact.owner".into()),
                &context,
            );
            assert_eq!(next, at(state, true), "{state:?}");
            assert_eq!(effects, [], "{state:?}");
        }
    }
}

#[test]
fn the_compact_owner_that_is_also_visible_going_away_is_the_visible_plugin_going_away() {
    let (next, effects) = transition(
        at(HOVERED, false),
        &Event::PluginGone(VISIBLE.into()),
        &last_page_gone(),
    );
    assert_eq!(next, at(NotchState::Collapsing, false));
    assert_eq!(effects, collapse());
}

#[test]
fn an_alert_while_the_panel_is_open_or_hidden_changes_nothing() {
    for state in [NotchState::Hidden, HOVERED, ALERT, NotchState::Collapsing] {
        let (next, effects) = transition(at(state, false), &Event::Alert(FOUR_SECONDS), &context());
        assert_eq!(next, at(state, false), "{state:?}");
        assert_eq!(effects, [], "{state:?}");
    }
}

// ---- System events (T-407) ----------------------------------------------------------------------

fn system(event: SystemEvent) -> Event {
    Event::System(event)
}

/// What hiding or sleeping does to whatever was running: every timer stops and hosts jump there.
fn stop() -> [Effect; 5] {
    [
        Effect::Cancel(Timer::Hover),
        Effect::Cancel(Timer::Collapse),
        Effect::Cancel(Timer::Settle),
        Effect::Cancel(Timer::Alert),
        Effect::Present(Animation::None),
    ]
}

fn locked(state: NotchState) -> Notch {
    Notch {
        locked: true,
        ..at(state, false)
    }
}

fn in_full_screen(state: NotchState) -> Notch {
    Notch {
        full_screen: true,
        ..at(state, false)
    }
}

/// Every state that shows something.
fn visible_states() -> Vec<NotchState> {
    let mut states = vec![NotchState::Idle, NotchState::Peek, NotchState::Collapsing];
    for (opened_by, focused) in all_expanding() {
        states.push(NotchState::Expanding { opened_by, focused });
        states.push(NotchState::Expanded { opened_by, focused });
    }
    states
}

#[test]
fn sleep_drops_to_idle_with_no_animation_from_any_visible_state() {
    for state in visible_states() {
        if state == NotchState::Idle {
            continue;
        }
        let (next, effects) =
            transition(at(state, true), &system(SystemEvent::WillSleep), &context());
        assert_eq!(next, at(NotchState::Idle, false), "{state:?}");
        assert_eq!(effects, stop(), "{state:?}");
    }
}

#[test]
fn sleep_during_expanding_stops_the_animation_timer() {
    let (next, effects) = transition(
        at(USER_HOVER, true),
        &system(SystemEvent::WillSleep),
        &context(),
    );
    assert_eq!(next.state, NotchState::Idle);
    assert!(
        effects.contains(&Effect::Cancel(Timer::Settle)),
        "{effects:?}"
    );
}

#[test]
fn sleep_with_a_panel_open_over_full_screen_goes_back_to_hidden() {
    let (next, effects) = transition(
        in_full_screen(FOCUSED),
        &system(SystemEvent::WillSleep),
        &context(),
    );
    assert_eq!(next, in_full_screen(NotchState::Hidden));
    assert_eq!(effects, stop());
}

#[test]
fn locking_hides_every_visible_state_with_no_animation() {
    for state in visible_states() {
        let (next, effects) = transition(
            at(state, true),
            &system(SystemEvent::ScreenLocked),
            &context(),
        );
        assert_eq!(next, locked(NotchState::Hidden), "{state:?}");
        assert_eq!(effects, stop(), "{state:?}");
    }
}

#[test]
fn unlocking_shows_the_idle_notch() {
    let (next, effects) = transition(
        locked(NotchState::Hidden),
        &system(SystemEvent::ScreenUnlocked),
        &context(),
    );
    assert_eq!(next, at(NotchState::Idle, false));
    assert_eq!(effects, [spring()]);
}

#[test]
fn waking_shows_a_notch_that_nothing_hides() {
    let (next, effects) = transition(
        at(NotchState::Hidden, false),
        &system(SystemEvent::DidWake),
        &context(),
    );
    assert_eq!(next, at(NotchState::Idle, false));
    assert_eq!(effects, [spring()]);
}

#[test]
fn waking_while_locked_stays_hidden() {
    let (next, effects) = transition(
        locked(NotchState::Hidden),
        &system(SystemEvent::DidWake),
        &context(),
    );
    assert_eq!(next, locked(NotchState::Hidden));
    assert_eq!(effects, []);
}

#[test]
fn full_screen_on_the_notch_display_hides_it() {
    for state in visible_states() {
        let (next, effects) = transition(at(state, true), &full_screen(&MAIN, true), &context());
        assert_eq!(next, in_full_screen(NotchState::Hidden), "{state:?}");
        assert_eq!(effects, stop(), "{state:?}");
    }
}

#[test]
fn full_screen_on_another_display_leaves_this_notch_alone() {
    let (next, effects) = transition(at(HOVERED, true), &full_screen(&OTHER, true), &context());
    assert_eq!(next, at(HOVERED, true));
    assert_eq!(effects, []);
    let (next, effects) = transition(
        in_full_screen(NotchState::Hidden),
        &full_screen(&OTHER, false),
        &context(),
    );
    assert_eq!(next, in_full_screen(NotchState::Hidden));
    assert_eq!(effects, []);
}

#[test]
fn full_screen_ending_shows_the_idle_notch() {
    let (next, effects) = transition(
        in_full_screen(NotchState::Hidden),
        &full_screen(&MAIN, false),
        &context(),
    );
    assert_eq!(next, at(NotchState::Idle, false));
    assert_eq!(effects, [spring()]);
}

#[test]
fn full_screen_ending_while_locked_stays_hidden_until_unlocked() {
    let both = Notch {
        locked: true,
        ..in_full_screen(NotchState::Hidden)
    };
    let (next, effects) = transition(both, &full_screen(&MAIN, false), &context());
    assert_eq!(next, locked(NotchState::Hidden));
    assert_eq!(effects, []);
    let (next, _) = transition(next, &system(SystemEvent::ScreenUnlocked), &context());
    assert_eq!(next, at(NotchState::Idle, false));
}

#[test]
fn unlocking_while_in_full_screen_stays_hidden() {
    let both = Notch {
        locked: true,
        ..in_full_screen(NotchState::Hidden)
    };
    let (next, effects) = transition(both, &system(SystemEvent::ScreenUnlocked), &context());
    assert_eq!(next, in_full_screen(NotchState::Hidden));
    assert_eq!(effects, []);
}

#[test]
fn with_the_setting_off_full_screen_hides_nothing() {
    let context = Context {
        hide_in_full_screen: false,
        ..context()
    };
    let (next, effects) = transition(at(HOVERED, true), &full_screen(&MAIN, true), &context);
    assert_eq!(
        next,
        Notch {
            full_screen: true,
            ..at(HOVERED, true)
        }
    );
    assert_eq!(effects, []);
}

#[test]
fn the_hotkey_works_over_full_screen_and_the_notch_hides_again_after() {
    let (open, effects) = transition(
        in_full_screen(NotchState::Hidden),
        &Event::Hotkey,
        &context(),
    );
    assert_eq!(open, in_full_screen(USER_CLICK));
    assert_eq!(effects, [settle(), spring()]);
    let (next, effects) = transition(
        in_full_screen(NotchState::Collapsing),
        &Event::Elapsed(Timer::Settle),
        &context(),
    );
    assert_eq!(next, in_full_screen(NotchState::Hidden));
    assert_eq!(effects, [Effect::Present(Animation::None)]);
}

#[test]
fn the_hotkey_does_nothing_while_locked() {
    let (next, effects) = transition(locked(NotchState::Hidden), &Event::Hotkey, &context());
    assert_eq!(next, locked(NotchState::Hidden));
    assert_eq!(effects, []);
}

#[test]
fn clock_changes_leave_the_state_alone() {
    for notch in all_notches() {
        let (next, effects) = transition(notch, &system(SystemEvent::ClockChanged), &context());
        assert_eq!(next, notch);
        assert_eq!(effects, []);
    }
}

#[test]
fn hide_in_full_screen_is_on_by_default() {
    assert!(Context::default().hide_in_full_screen);
}
