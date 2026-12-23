//! Priority (spec §9.3): category defaults, the user's order overrides them, ties go to the most
//! recently activated.

use std::time::Duration;

use notcho_core::presentation::{Plugin, Registry, default_priority};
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

fn order(ids: &[&str]) -> Vec<String> {
    ids.iter().map(ToString::to_string).collect()
}

#[test]
fn categories_have_the_spec_priorities() {
    assert_eq!(default_priority(Category::Alert), 90);
    assert_eq!(default_priority(Category::Media), 50);
    assert_eq!(default_priority(Category::Progress), 40);
    assert_eq!(default_priority(Category::Widget), 20);
    assert_eq!(default_priority(Category::Ambient), 10);
}

#[test]
fn without_a_user_order_the_category_decides() {
    let registry = registry([
        plugin("ambient", Category::Ambient),
        plugin("widget", Category::Widget),
        plugin("alert", Category::Alert),
        plugin("progress", Category::Progress),
        plugin("media", Category::Media),
    ]);
    assert_eq!(
        registry.by_priority(),
        ["alert", "media", "progress", "widget", "ambient"]
    );
}

#[test]
fn the_user_order_overrides_the_category() {
    let mut registry = registry([
        plugin("alert", Category::Alert),
        plugin("ambient", Category::Ambient),
        plugin("media", Category::Media),
    ]);
    registry.set_user_order(order(&["ambient", "media", "alert"]));
    assert_eq!(registry.by_priority(), ["ambient", "media", "alert"]);
}

#[test]
fn a_user_order_naming_uninstalled_plugins_ignores_them() {
    let mut registry = registry([plugin("a", Category::Widget), plugin("b", Category::Widget)]);
    registry.set_user_order(order(&["gone", "b", "also-gone", "a"]));
    assert_eq!(registry.by_priority(), ["b", "a"]);
}

#[test]
fn a_plugin_not_in_the_user_order_goes_after_the_ordered_ones_by_category() {
    let mut registry = registry([
        plugin("ordered", Category::Ambient),
        plugin("new-widget", Category::Widget),
        plugin("new-alert", Category::Alert),
    ]);
    registry.set_user_order(order(&["ordered"]));
    assert_eq!(
        registry.by_priority(),
        ["ordered", "new-alert", "new-widget"]
    );
}

#[test]
fn a_tie_goes_to_the_most_recently_activated() {
    let mut registry = registry([
        plugin("a", Category::Media),
        plugin("b", Category::Media),
        plugin("c", Category::Media),
    ]);
    registry.set_active("b", true, Duration::ZERO);
    registry.set_active("a", true, Duration::ZERO);
    assert_eq!(registry.by_priority(), ["a", "b", "c"]);
    registry.set_active("b", false, Duration::ZERO);
    registry.set_active("b", true, Duration::ZERO);
    assert_eq!(registry.by_priority(), ["b", "a", "c"]);
}

#[test]
fn recency_never_beats_category() {
    let mut registry = registry([
        plugin("media", Category::Media),
        plugin("alert", Category::Alert),
    ]);
    registry.set_active("media", true, Duration::ZERO);
    assert_eq!(registry.by_priority(), ["alert", "media"]);
}

#[test]
fn the_same_category_and_recency_falls_back_to_the_id() {
    let registry = registry([plugin("b", Category::Widget), plugin("a", Category::Widget)]);
    assert_eq!(registry.by_priority(), ["a", "b"]);
}

#[test]
fn a_later_user_order_replaces_the_earlier_one() {
    let mut registry = registry([plugin("a", Category::Widget), plugin("b", Category::Widget)]);
    registry.set_user_order(order(&["b"]));
    registry.set_user_order(order(&["a"]));
    assert_eq!(registry.by_priority(), ["a", "b"]);
}
