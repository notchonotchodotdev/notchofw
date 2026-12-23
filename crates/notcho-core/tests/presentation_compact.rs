//! Compact slot ownership (spec §9.3): the active plugin with the highest priority owns both
//! compact slots.

use std::time::Duration;

use notcho_core::presentation::{Plugin, Registry};
use notcho_protocol::manifest::{Category, Presentation};

fn plugin(id: &str, category: Category) -> Plugin {
    Plugin {
        id: id.into(),
        category,
        presentation: Presentation::OnDemand,
        has_page: true,
        may_alert: false,
    }
}

fn registry(plugins: impl IntoIterator<Item = Plugin>) -> Registry {
    let mut registry = Registry::default();
    for plugin in plugins {
        registry.add(plugin);
    }
    registry
}

fn activate(registry: &mut Registry, id: &str) {
    registry.set_active(id, true, Duration::ZERO);
}

#[test]
fn with_no_active_plugins_nobody_owns_the_slots() {
    let registry = registry([plugin("a", Category::Alert)]);
    assert_eq!(registry.compact_owner(), None);
}

#[test]
fn the_highest_priority_active_plugin_owns_the_slots() {
    let mut registry = registry([
        plugin("widget", Category::Widget),
        plugin("media", Category::Media),
        plugin("alert", Category::Alert),
    ]);
    activate(&mut registry, "widget");
    activate(&mut registry, "media");
    assert_eq!(registry.compact_owner(), Some("media"));
}

#[test]
fn a_persistent_plugin_owns_the_slots_from_load() {
    let registry = registry([Plugin {
        presentation: Presentation::Persistent,
        ..plugin("clock", Category::Ambient)
    }]);
    assert_eq!(registry.compact_owner(), Some("clock"));
}

#[test]
fn among_equals_the_most_recently_activated_owns_the_slots() {
    let mut registry = registry([plugin("a", Category::Media), plugin("b", Category::Media)]);
    activate(&mut registry, "b");
    activate(&mut registry, "a");
    assert_eq!(registry.compact_owner(), Some("a"));
}

#[test]
fn when_the_owner_deactivates_the_next_takes_over() {
    let mut registry = registry([
        plugin("media", Category::Media),
        plugin("widget", Category::Widget),
    ]);
    activate(&mut registry, "widget");
    activate(&mut registry, "media");
    registry.set_active("media", false, Duration::ZERO);
    assert_eq!(registry.compact_owner(), Some("widget"));
    registry.set_active("widget", false, Duration::ZERO);
    assert_eq!(registry.compact_owner(), None);
}

#[test]
fn when_the_owner_crashes_the_next_takes_over() {
    let mut registry = registry([
        plugin("media", Category::Media),
        plugin("widget", Category::Widget),
    ]);
    activate(&mut registry, "widget");
    activate(&mut registry, "media");
    registry.remove("media");
    assert_eq!(registry.compact_owner(), Some("widget"));
}

#[test]
fn reordering_priority_while_an_owner_is_shown_hands_the_slots_over() {
    let mut registry = registry([
        plugin("media", Category::Media),
        plugin("widget", Category::Widget),
    ]);
    activate(&mut registry, "widget");
    activate(&mut registry, "media");
    registry.set_user_order(vec!["widget".into()]);
    assert_eq!(registry.compact_owner(), Some("widget"));
}

#[test]
fn an_inactive_plugin_the_user_ranks_first_does_not_own_the_slots() {
    let mut registry = registry([
        plugin("media", Category::Media),
        plugin("widget", Category::Widget),
    ]);
    activate(&mut registry, "widget");
    registry.set_user_order(vec!["media".into()]);
    assert_eq!(registry.compact_owner(), Some("widget"));
}

#[test]
fn ownership_says_why_a_plugin_does_or_doesnt_own_the_compact_slots() {
    use notcho_core::presentation::Ownership;
    let mut registry = Registry::default();
    for (id, category) in [("media", Category::Media), ("widget", Category::Widget)] {
        registry.add(Plugin {
            id: id.into(),
            category,
            presentation: Presentation::OnDemand,
            has_page: false,
            may_alert: false,
        });
    }
    assert_eq!(registry.ownership("ghost"), None);
    assert_eq!(registry.ownership("media"), Some(Ownership::Inactive));
    registry.set_active("widget", true, Duration::ZERO);
    assert_eq!(registry.ownership("widget"), Some(Ownership::Owner));
    registry.set_active("media", true, Duration::ZERO);
    assert_eq!(registry.ownership("media"), Some(Ownership::Owner));
    assert_eq!(
        registry.ownership("widget"),
        Some(Ownership::OutRanked { by: "media".into() })
    );
}
