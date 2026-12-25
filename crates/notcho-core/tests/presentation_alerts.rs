//! Alerts (spec §9.4): permission, duration, the 30 s rate limit, priority against the compact
//! owner, and the 60 s queue while the panel is open.

use std::time::Duration;

use notcho_core::presentation::{
    Alerts, Grant, Granted, Plugin, Refusal, Registry, Request, Wait, alert_duration,
};
use notcho_core::state::Notch;
use notcho_protocol::manifest::{Category, Presentation};
use notcho_protocol::state::{NotchState, OpenedBy};

const DEFAULT: Duration = Duration::from_secs(4);
const MAX: Duration = Duration::from_secs(8);
const TTL: Duration = Duration::from_secs(60);

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn alerter(id: &str, category: Category) -> Plugin {
    Plugin {
        id: id.into(),
        category,
        presentation: Presentation::OnDemand,
        has_page: true,
        may_alert: true,
    }
}

fn registry(plugins: impl IntoIterator<Item = Plugin>) -> Registry {
    let mut registry = Registry::default();
    for plugin in plugins {
        registry.add(plugin);
    }
    registry
}

fn notch(state: NotchState) -> Notch {
    Notch {
        state,
        ..Notch::default()
    }
}

fn idle() -> Notch {
    Notch::default()
}

fn open() -> Notch {
    notch(NotchState::Expanded {
        opened_by: OpenedBy::User,
        focused: false,
    })
}

fn shown(plugin: &str, duration: Duration) -> Grant {
    Grant {
        shown: Some(Granted {
            plugin: plugin.into(),
            duration,
        }),
        ..Grant::default()
    }
}

fn refused(plugin: &str, reason: Refusal) -> Grant {
    Grant {
        refused: vec![(plugin.into(), reason)],
        ..Grant::default()
    }
}

fn waiting(plugins: &[(&str, Wait)]) -> Grant {
    Grant {
        waiting: plugins
            .iter()
            .map(|(p, w)| ((*p).into(), w.clone()))
            .collect(),
        ..Grant::default()
    }
}

fn busy(plugin: &str) -> Grant {
    waiting(&[(plugin, Wait::NotchBusy)])
}

fn out_ranked(by: &str) -> Wait {
    Wait::OutRanked { by: by.into() }
}

fn queued(at: Duration) -> Request {
    Request::Queued { expires: at + TTL }
}

#[test]
fn durations_default_to_4_s_and_are_clamped_to_8_s() {
    assert_eq!(alert_duration(None), DEFAULT);
    assert_eq!(alert_duration(Some(2_500.0)), Duration::from_millis(2_500));
    assert_eq!(alert_duration(Some(8_000.0)), MAX);
    assert_eq!(alert_duration(Some(8_001.0)), MAX);
    assert_eq!(alert_duration(Some(f64::INFINITY)), MAX);
}

#[test]
fn a_duration_that_is_not_positive_or_not_a_number_takes_the_default() {
    for millis in [0.0, -0.0, -1.0, f64::NAN, f64::NEG_INFINITY] {
        assert_eq!(alert_duration(Some(millis)), DEFAULT, "{millis}");
    }
}

#[test]
fn a_fraction_of_a_millisecond_is_kept() {
    assert_eq!(alert_duration(Some(0.5)), Duration::from_micros(500));
}

#[test]
fn an_unknown_plugin_is_refused() {
    let mut alerts = Alerts::default();
    let registry = Registry::default();
    assert_eq!(
        alerts.request(&registry, "ghost", None, secs(0)),
        Request::Refused(Refusal::NotLoaded)
    );
}

fn pageless(id: &str) -> Plugin {
    Plugin {
        has_page: false,
        ..alerter(id, Category::Alert)
    }
}

#[test]
fn a_plugin_whose_first_frame_had_no_page_is_refused() {
    let mut registry = registry([pageless("a")]);
    registry.rendered("a", false);
    let mut alerts = Alerts::default();
    assert_eq!(
        alerts.request(&registry, "a", None, secs(0)),
        Request::Refused(Refusal::NoPage)
    );
}

#[test]
fn an_alert_asked_before_the_first_frame_waits_for_it_then_shows() {
    // `onLoad` runs before the SDK sends its first frame, which brings the page.
    let mut registry = registry([pageless("a")]);
    let mut alerts = Alerts::default();
    assert_eq!(
        alerts.request(&registry, "a", None, secs(0)),
        queued(secs(0))
    );
    assert_eq!(
        alerts.grant(&registry, idle(), secs(0)),
        waiting(&[("a", Wait::FirstFrame)])
    );
    registry.rendered("a", true);
    assert_eq!(
        alerts.grant(&registry, idle(), secs(0)),
        shown("a", DEFAULT)
    );
}

#[test]
fn an_alert_asked_before_a_first_frame_without_a_page_is_refused_then() {
    let mut registry = registry([pageless("a")]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    registry.rendered("a", false);
    assert_eq!(
        alerts.grant(&registry, open(), secs(0)),
        refused("a", Refusal::NoPage)
    );
}

#[test]
fn an_alert_waiting_for_its_first_frame_with_the_panel_open_waits_for_both() {
    let registry = registry([pageless("a"), alerter("b", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    alerts.request(&registry, "b", None, secs(0));
    assert_eq!(
        alerts.grant(&registry, open(), secs(0)),
        waiting(&[("b", Wait::NotchBusy), ("a", Wait::FirstFrame)])
    );
    assert_eq!(
        alerts.grant(&registry, idle(), secs(0)).waiting,
        [("a".into(), Wait::FirstFrame)]
    );
    assert_eq!(
        alerts.grant(&registry, idle(), TTL),
        refused("a", Refusal::Expired),
        "the 60 s count while it waits"
    );
}

#[test]
fn a_page_rendered_later_still_counts() {
    let mut registry = registry([pageless("a")]);
    registry.rendered("a", false);
    registry.rendered("a", true);
    let mut alerts = Alerts::default();
    assert_eq!(
        alerts.request(&registry, "a", None, secs(0)),
        queued(secs(0))
    );
}

#[test]
fn an_alert_with_the_panel_closed_is_shown_for_its_duration() {
    let registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    assert_eq!(
        alerts.request(&registry, "a", Some(6_000.0), secs(5)),
        queued(secs(5))
    );
    assert_eq!(
        alerts.grant(&registry, idle(), secs(5)),
        shown("a", secs(6))
    );
    assert_eq!(alerts.grant(&registry, idle(), secs(5)), Grant::default());
}

#[test]
fn an_alert_shows_when_its_priority_is_at_least_the_compact_owners() {
    let mut registry = registry([
        alerter("media", Category::Media),
        alerter("other", Category::Media),
    ]);
    registry.set_active("media", true, secs(0));
    let mut alerts = Alerts::default();
    alerts.request(&registry, "other", None, secs(0));
    assert_eq!(
        alerts.grant(&registry, idle(), secs(0)),
        shown("other", DEFAULT)
    );
}

#[test]
fn the_compact_owner_may_alert() {
    let mut registry = registry([alerter("a", Category::Widget)]);
    registry.set_active("a", true, secs(0));
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    assert_eq!(
        alerts.grant(&registry, idle(), secs(0)),
        shown("a", DEFAULT)
    );
}

#[test]
fn an_alert_below_the_compact_owners_priority_is_refused() {
    let mut registry = registry([
        alerter("media", Category::Media),
        alerter("widget", Category::Widget),
    ]);
    registry.set_active("media", true, secs(0));
    let mut alerts = Alerts::default();
    alerts.request(&registry, "widget", None, secs(0));
    assert_eq!(
        alerts.grant(&registry, idle(), secs(0)),
        refused(
            "widget",
            Refusal::BelowOwner {
                owner: "media".into()
            }
        )
    );
}

#[test]
fn priority_follows_the_users_order_not_the_category() {
    let mut registry = registry([
        alerter("media", Category::Media),
        alerter("widget", Category::Widget),
    ]);
    registry.set_user_order(vec!["widget".into()]);
    registry.set_active("media", true, secs(0));
    let mut alerts = Alerts::default();
    alerts.request(&registry, "widget", None, secs(0));
    assert_eq!(
        alerts.grant(&registry, idle(), secs(0)),
        shown("widget", DEFAULT)
    );
}

#[test]
fn two_alerts_in_the_same_tick_show_the_higher_priority_and_queue_the_other() {
    let registry = registry([
        alerter("widget", Category::Widget),
        alerter("alert", Category::Alert),
    ]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "widget", None, secs(0));
    alerts.request(&registry, "alert", None, secs(0));
    assert_eq!(
        alerts.grant(&registry, idle(), secs(0)),
        Grant {
            waiting: vec![("widget".into(), out_ranked("alert"))],
            ..shown("alert", DEFAULT)
        }
    );
    assert_eq!(alerts.grant(&registry, open(), secs(1)), busy("widget"));
    assert_eq!(
        alerts.grant(&registry, idle(), secs(9)),
        shown("widget", DEFAULT)
    );
}

#[test]
fn an_alert_while_another_shows_is_queued() {
    let registry = registry([alerter("a", Category::Alert), alerter("b", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    alerts.grant(&registry, idle(), secs(0));
    assert_eq!(
        alerts.request(&registry, "b", None, secs(1)),
        queued(secs(1))
    );
    let alert_panel = notch(NotchState::Expanded {
        opened_by: OpenedBy::Alert,
        focused: false,
    });
    assert_eq!(alerts.grant(&registry, alert_panel, secs(1)), busy("b"));
    assert_eq!(
        alerts.grant(&registry, idle(), secs(5)),
        shown("b", DEFAULT)
    );
}

#[test]
fn no_alert_shows_while_the_panel_opens_closes_or_is_hidden() {
    let registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    for state in [
        NotchState::Expanding {
            opened_by: OpenedBy::User,
            focused: true,
        },
        NotchState::Collapsing,
        NotchState::Hidden,
    ] {
        assert_eq!(
            alerts.grant(&registry, notch(state), secs(1)),
            busy("a"),
            "{state:?}"
        );
    }
}

#[test]
fn queued_alerts_are_shown_in_priority_order_after_collapse() {
    let registry = registry([
        alerter("ambient", Category::Ambient),
        alerter("progress", Category::Progress),
        alerter("media", Category::Media),
    ]);
    let mut alerts = Alerts::default();
    for id in ["ambient", "progress", "media"] {
        alerts.request(&registry, id, None, secs(0));
    }
    assert_eq!(
        alerts.grant(&registry, open(), secs(1)),
        waiting(&[
            ("media", Wait::NotchBusy),
            ("progress", Wait::NotchBusy),
            ("ambient", Wait::NotchBusy),
        ]),
        "waiting in the order they will show"
    );
    assert_eq!(
        alerts.grant(&registry, idle(), secs(2)),
        Grant {
            waiting: vec![
                ("progress".into(), out_ranked("media")),
                ("ambient".into(), out_ranked("media")),
            ],
            ..shown("media", DEFAULT)
        }
    );
    assert_eq!(
        alerts.grant(&registry, idle(), secs(7)),
        Grant {
            waiting: vec![("ambient".into(), out_ranked("progress"))],
            ..shown("progress", DEFAULT)
        }
    );
    assert_eq!(
        alerts.grant(&registry, idle(), secs(12)),
        shown("ambient", DEFAULT)
    );
}

#[test]
fn a_queued_alert_that_outlives_its_ttl_resolves_false() {
    let registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(10));
    assert_eq!(alerts.expire(secs(69)), Vec::<String>::new());
    assert_eq!(alerts.expire(secs(70)), vec!["a".to_owned()]);
    assert_eq!(alerts.expire(secs(70)), Vec::<String>::new());
    assert_eq!(alerts.grant(&registry, idle(), secs(70)), Grant::default());
}

#[test]
fn a_late_grant_refuses_an_expired_alert_instead_of_showing_it() {
    let registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    assert_eq!(
        alerts.grant(&registry, idle(), TTL),
        refused("a", Refusal::Expired)
    );
}

#[test]
fn an_alert_queued_while_open_expires_in_the_tick_its_ttl_ends() {
    let registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    assert_eq!(
        alerts.grant(&registry, open(), TTL),
        refused("a", Refusal::Expired)
    );
}

#[test]
fn unloading_a_plugin_resolves_its_queued_alert_false() {
    let mut registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    registry.remove("a");
    assert!(alerts.remove("a"));
    assert!(!alerts.remove("a"));
    assert_eq!(alerts.grant(&registry, idle(), secs(1)), Grant::default());
}

#[test]
fn a_queued_alert_whose_plugin_is_gone_is_refused_at_grant() {
    let mut registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    registry.remove("a");
    assert_eq!(
        alerts.grant(&registry, idle(), secs(1)),
        refused("a", Refusal::NotLoaded)
    );
}

#[test]
fn a_second_request_inside_30_s_is_refused_at_once() {
    let registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(10));
    alerts.grant(&registry, idle(), secs(10));
    assert_eq!(
        alerts.request(&registry, "a", None, secs(39)),
        Request::Refused(Refusal::TooSoon)
    );
    assert_eq!(
        alerts.request(&registry, "a", None, secs(40)),
        queued(secs(40))
    );
}

#[test]
fn a_refused_request_does_not_restart_the_30_s() {
    let registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    alerts.grant(&registry, idle(), secs(0));
    alerts.request(&registry, "a", None, secs(20));
    assert_eq!(
        alerts.request(&registry, "a", None, secs(30)),
        queued(secs(30))
    );
}

#[test]
fn a_plugin_queues_one_alert_at_a_time() {
    let registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    assert_eq!(
        alerts.request(&registry, "a", None, secs(45)),
        Request::Refused(Refusal::AlreadyQueued)
    );
    assert_eq!(
        alerts.grant(&registry, idle(), secs(46)),
        shown("a", DEFAULT)
    );
}

#[test]
fn an_alert_during_sleep_waits_for_wake() {
    let registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    assert_eq!(
        alerts.grant(&registry, notch(NotchState::Hidden), secs(0)),
        busy("a")
    );
    assert_eq!(
        alerts.grant(&registry, idle(), secs(30)),
        shown("a", DEFAULT)
    );
}

#[test]
fn an_alert_queued_through_a_long_sleep_resolves_false() {
    let registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    alerts.grant(&registry, notch(NotchState::Hidden), secs(0));
    assert_eq!(
        alerts.grant(&registry, idle(), secs(3_600)),
        refused("a", Refusal::Expired)
    );
}

#[test]
fn a_queued_alert_refused_with_the_panel_closed_names_the_owner_it_lost_to() {
    let mut registry = registry([
        alerter("media", Category::Media),
        alerter("widget", Category::Widget),
        alerter("ambient", Category::Ambient),
    ]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "widget", None, secs(0));
    alerts.request(&registry, "ambient", None, secs(0));
    registry.set_active("media", true, secs(0));
    assert_eq!(
        alerts.grant(&registry, idle(), secs(1)).refused,
        vec![
            (
                "widget".into(),
                Refusal::BelowOwner {
                    owner: "media".into()
                }
            ),
            (
                "ambient".into(),
                Refusal::BelowOwner {
                    owner: "media".into()
                }
            ),
        ]
    );
}

#[test]
fn an_expired_alert_and_a_waiting_one_each_have_their_reason() {
    let registry = registry([alerter("a", Category::Alert), alerter("b", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    alerts.request(&registry, "b", None, secs(30));
    assert_eq!(
        alerts.grant(&registry, open(), TTL),
        Grant {
            refused: vec![("a".into(), Refusal::Expired)],
            waiting: vec![("b".into(), Wait::NotchBusy)],
            ..Grant::default()
        }
    );
}

#[test]
fn a_queued_alert_whose_plugin_is_gone_is_refused_even_with_the_panel_open() {
    let mut registry = registry([alerter("a", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    registry.remove("a");
    assert_eq!(
        alerts.grant(&registry, open(), secs(1)),
        refused("a", Refusal::NotLoaded)
    );
}

#[test]
fn a_grant_changed_at_run_time_reaches_the_registry() {
    let mut plugin = alerter("a", Category::Alert);
    plugin.may_alert = false;
    let mut registry = registry([plugin]);
    registry.set_may_alert("a", true);
    assert!(registry.plugin("a").unwrap().may_alert);
    registry.set_may_alert("gone", true);
    assert!(
        registry.plugin("gone").is_none(),
        "not loaded: nothing to change"
    );
}

#[test]
fn a_queued_alert_whose_grant_was_revoked_is_refused_at_grant() {
    let mut registry = registry([alerter("a", Category::Alert), alerter("b", Category::Alert)]);
    let mut alerts = Alerts::default();
    alerts.request(&registry, "a", None, secs(0));
    alerts.request(&registry, "b", None, secs(0));
    registry.set_may_alert("a", false);
    assert_eq!(
        alerts.grant(&registry, idle(), secs(1)),
        Grant {
            refused: vec![("a".into(), Refusal::Revoked)],
            ..shown("b", DEFAULT)
        }
    );
}
