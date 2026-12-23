//! A user action beats a plugin's request (spec §9.4 rule 5): the driver applies a tick's user
//! events to the state machine first and grants alerts after, so a user who points at, clicks
//! or opens the notch in the same tick as an alert keeps the notch.

use std::time::Duration;

use notcho_core::presentation::{Alerts, Grant, Granted, Plugin, Registry, Wait};
use notcho_core::state::{Context, Event, Notch, transition};
use notcho_protocol::event::PointerKind;
use notcho_protocol::manifest::{Category, Presentation};
use notcho_protocol::state::{NotchState, OpenedBy};

const NOW: Duration = Duration::ZERO;

fn registry() -> Registry {
    let mut registry = Registry::default();
    registry.add(Plugin {
        id: "a".into(),
        category: Category::Alert,
        presentation: Presentation::OnDemand,
        has_page: true,
        may_alert: true,
    });
    registry
}

fn context() -> Context<'static> {
    Context {
        has_pages: true,
        ..Context::default()
    }
}

/// One tick: the user's events go to the machine, then the queued alerts are weighed.
fn tick(
    notch: Notch,
    events: &[Event],
    alerts: &mut Alerts,
    registry: &Registry,
) -> (Notch, Grant) {
    let notch = events
        .iter()
        .fold(notch, |notch, event| transition(notch, event, &context()).0);
    (notch, alerts.grant(registry, notch, NOW))
}

fn shown() -> Grant {
    Grant {
        shown: Some(Granted {
            plugin: "a".into(),
            duration: Duration::from_secs(4),
        }),
        ..Grant::default()
    }
}

fn waits(reason: Wait) -> Grant {
    Grant {
        waiting: vec![("a".into(), reason)],
        ..Grant::default()
    }
}

#[test]
fn a_hover_in_the_same_tick_as_an_alert_keeps_the_notch_for_the_user() {
    let registry = registry();
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, NOW);
    let enter = [Event::Pointer(PointerKind::Enter)];
    let (notch, grant) = tick(Notch::default(), &enter, &mut alerts, &registry);
    assert_eq!(notch.state, NotchState::Peek);
    assert_eq!(grant, waits(Wait::UserPointing));
}

#[test]
fn the_alert_waits_while_the_pointer_rests_on_the_notch_and_shows_once_it_leaves() {
    let registry = registry();
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, NOW);
    let enter = [Event::Pointer(PointerKind::Enter)];
    let (peek, _) = tick(Notch::default(), &enter, &mut alerts, &registry);
    let (peek, grant) = tick(peek, &[], &mut alerts, &registry);
    assert_eq!(grant, waits(Wait::UserPointing));
    let exit = [Event::Pointer(PointerKind::Exit)];
    let (idle, grant) = tick(peek, &exit, &mut alerts, &registry);
    assert_eq!(idle.state, NotchState::Idle);
    assert_eq!(grant, shown());
}

#[test]
fn the_hotkey_in_the_same_tick_as_an_alert_opens_the_panel_for_the_user() {
    let registry = registry();
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, NOW);
    let (notch, grant) = tick(Notch::default(), &[Event::Hotkey], &mut alerts, &registry);
    assert_eq!(
        notch.state,
        NotchState::Expanding {
            opened_by: OpenedBy::User,
            focused: true,
        }
    );
    assert_eq!(grant, waits(Wait::NotchBusy));
}

#[test]
fn an_alert_with_the_pointer_away_still_shows() {
    let registry = registry();
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, NOW);
    let (_, grant) = tick(Notch::default(), &[], &mut alerts, &registry);
    assert_eq!(grant, shown());
}

#[test]
fn a_panel_collapsed_under_the_pointer_keeps_the_alert_waiting() {
    let registry = registry();
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, NOW);
    let under_pointer = Notch {
        pointer_inside: true,
        ..Notch::default()
    };
    assert_eq!(
        alerts.grant(&registry, under_pointer, NOW),
        waits(Wait::UserPointing)
    );
}
