//! The presentation manager's active registry (spec §9.3): `setActive`, persistent plugins,
//! activation order and the 10-per-second rate limit with coalescing.

use std::time::Duration;

use notcho_core::presentation::{Plugin, Registry, SetActive, left_and_joined};
use notcho_protocol::manifest::{Category, Presentation};

const SECOND: Duration = Duration::from_secs(1);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn on_demand(id: &str) -> Plugin {
    Plugin {
        id: id.into(),
        category: Category::Widget,
        presentation: Presentation::OnDemand,
        has_page: true,
        may_alert: false,
    }
}

fn persistent(id: &str) -> Plugin {
    Plugin {
        presentation: Presentation::Persistent,
        ..on_demand(id)
    }
}

fn registry(plugins: impl IntoIterator<Item = Plugin>) -> Registry {
    let mut registry = Registry::default();
    for plugin in plugins {
        registry.add(plugin);
    }
    registry
}

#[test]
fn an_on_demand_plugin_starts_inactive() {
    let registry = registry([on_demand("a")]);
    assert!(!registry.is_active("a"));
    assert!(registry.active().is_empty());
}

#[test]
fn set_active_true_activates_and_false_deactivates() {
    let mut registry = registry([on_demand("a")]);
    assert_eq!(registry.set_active("a", true, ms(0)), SetActive::Applied);
    assert!(registry.is_active("a"));
    assert_eq!(registry.set_active("a", false, ms(1)), SetActive::Applied);
    assert!(!registry.is_active("a"));
}

#[test]
fn set_active_true_twice_changes_nothing_the_second_time() {
    let mut registry = registry([on_demand("a")]);
    registry.set_active("a", true, ms(0));
    assert_eq!(registry.set_active("a", true, ms(1)), SetActive::Unchanged);
    assert!(registry.is_active("a"));
}

#[test]
fn set_active_false_when_not_active_changes_nothing() {
    let mut registry = registry([on_demand("a")]);
    assert_eq!(registry.set_active("a", false, ms(0)), SetActive::Unchanged);
    assert!(!registry.is_active("a"));
}

#[test]
fn a_persistent_plugin_is_active_from_load_and_ignores_set_active_false() {
    let mut registry = registry([persistent("p")]);
    assert!(registry.is_active("p"));
    assert_eq!(registry.set_active("p", false, ms(0)), SetActive::Unchanged);
    assert_eq!(registry.set_active("p", true, ms(1)), SetActive::Unchanged);
    assert!(registry.is_active("p"));
}

#[test]
fn a_disabled_plugin_is_never_active() {
    let mut registry = registry([on_demand("a")]);
    registry.set_active("a", true, ms(0));
    registry.remove("a");
    assert!(!registry.is_active("a"));
    assert!(registry.active().is_empty());
    assert_eq!(registry.set_active("a", true, ms(1)), SetActive::Unchanged);
    assert!(!registry.is_active("a"));
    assert_eq!(registry.flush("a", SECOND), SetActive::Unchanged);
}

#[test]
fn removing_one_plugin_leaves_the_others() {
    let mut registry = registry([on_demand("a"), on_demand("b")]);
    registry.set_active("a", true, ms(0));
    registry.set_active("b", true, ms(0));
    registry.remove("a");
    assert_eq!(registry.active(), ["b"]);
}

#[test]
fn a_new_copy_in_a_plugin_s_place_keeps_its_active_state_and_page_until_its_first_frame() {
    let mut registry = registry([on_demand("a"), on_demand("b")]);
    registry.set_active("a", true, ms(0));
    registry.set_active("b", true, ms(1));
    let new_copy = Plugin {
        has_page: false,
        ..on_demand("a")
    };
    registry.add(new_copy.clone());
    assert_eq!(registry.active(), ["b", "a"], "still active, in its order");
    assert_eq!(registry.pages(), ["b", "a"], "its page stays");
    registry.rendered("a", false);
    assert_eq!(registry.pages(), ["b"], "its first frame had no page");
    registry.rendered("a", true);
    registry.rendered("a", false);
    assert_eq!(
        registry.pages(),
        ["b", "a"],
        "later frames don't take it away"
    );
    // How often it changed carries over, so a reload can't beat the rate limit.
    for i in 0..20 {
        registry.set_active("a", i % 2 == 0, ms(2));
    }
    registry.add(new_copy);
    assert!(matches!(
        registry.set_active("a", true, ms(3)),
        SetActive::Deferred { .. }
    ));
}

#[test]
fn a_new_copy_in_a_plugin_s_place_counts_as_leaving_and_joining_the_stage() {
    let mut registry = registry([on_demand("a"), on_demand("b")]);
    let before = registry.copies();
    assert_eq!(
        left_and_joined(&before, &registry.copies()),
        (vec![], vec![])
    );
    registry.add(on_demand("a"));
    registry.remove("b");
    registry.add(on_demand("c"));
    let after = registry.copies();
    assert_eq!(after.keys().collect::<Vec<_>>(), ["a", "c"]);
    assert_eq!(
        left_and_joined(&before, &after),
        (vec!["a", "b"], vec!["a", "c"])
    );
}

#[test]
fn active_lists_the_most_recently_activated_first() {
    let mut registry = registry([
        on_demand("a"),
        on_demand("b"),
        on_demand("c"),
        persistent("p"),
    ]);
    registry.set_active("b", true, ms(0));
    registry.set_active("a", true, ms(1));
    registry.set_active("c", true, ms(2));
    registry.set_active("b", false, ms(3));
    registry.set_active("b", true, ms(4));
    assert_eq!(registry.active(), ["b", "c", "a", "p"]);
}

#[test]
fn ten_changes_in_a_second_all_apply() {
    let mut registry = registry([on_demand("a")]);
    for i in 0..10 {
        assert_eq!(
            registry.set_active("a", i % 2 == 0, ms(i * 10)),
            SetActive::Applied
        );
    }
}

#[test]
fn the_eleventh_change_in_a_second_waits_for_the_oldest_to_age_out() {
    let mut registry = registry([on_demand("a")]);
    for i in 0..10 {
        registry.set_active("a", i % 2 == 0, ms(100 + i * 10));
    }
    assert!(!registry.is_active("a"));
    let until = ms(100) + SECOND;
    assert_eq!(
        registry.set_active("a", true, ms(200)),
        SetActive::Deferred { until }
    );
    assert!(!registry.is_active("a"));
    assert_eq!(
        registry.flush("a", until - ms(1)),
        SetActive::Deferred { until }
    );
    assert!(!registry.is_active("a"));
    assert_eq!(registry.flush("a", until), SetActive::Applied);
    assert!(registry.is_active("a"));
    assert_eq!(registry.flush("a", until), SetActive::Unchanged);
}

#[test]
fn a_hundred_toggles_in_a_second_coalesce_into_the_last_request() {
    let mut registry = registry([on_demand("a")]);
    let outcomes: Vec<_> = (0..100)
        .map(|i| registry.set_active("a", i % 2 == 1, ms(i * 10)))
        .collect();
    let applied = outcomes
        .iter()
        .filter(|o| **o == SetActive::Applied)
        .count();
    assert_eq!(applied, 10, "the first call (false) changes nothing");
    let until = ms(10) + SECOND;
    assert!(outcomes[11..].iter().all(
        |o| matches!(o, SetActive::Deferred { until: u } if *u == until)
            || *o == SetActive::Unchanged
    ));
    assert!(!registry.is_active("a"));
    assert_eq!(registry.flush("a", until), SetActive::Applied);
    assert!(
        registry.is_active("a"),
        "the last request (i = 99) was true"
    );
}

#[test]
fn a_deferred_request_cancelled_by_its_opposite_changes_nothing() {
    let mut registry = registry([on_demand("a")]);
    for i in 0..10 {
        registry.set_active("a", i % 2 == 0, ms(i));
    }
    registry.set_active("a", true, ms(20));
    assert_eq!(
        registry.set_active("a", false, ms(30)),
        SetActive::Unchanged
    );
    assert_eq!(registry.flush("a", SECOND), SetActive::Unchanged);
    assert!(!registry.is_active("a"));
}

#[test]
fn a_request_after_the_window_passes_applies_without_a_flush() {
    let mut registry = registry([on_demand("a")]);
    for i in 0..10 {
        registry.set_active("a", i % 2 == 0, ms(i));
    }
    registry.set_active("a", true, ms(20));
    assert_eq!(registry.set_active("a", true, SECOND), SetActive::Applied);
    assert!(registry.is_active("a"));
}

#[test]
fn the_rate_limit_is_per_plugin() {
    let mut registry = registry([on_demand("a"), on_demand("b")]);
    for i in 0..10 {
        registry.set_active("a", i % 2 == 0, ms(i));
    }
    assert_eq!(registry.set_active("b", true, ms(20)), SetActive::Applied);
}

#[test]
fn a_persistent_plugin_counts_as_activated_when_it_loads() {
    let mut registry = registry([on_demand("a")]);
    registry.set_active("a", true, ms(0));
    registry.add(persistent("p"));
    assert_eq!(registry.active(), ["p", "a"]);
}
