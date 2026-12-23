//! The expanded panel's pages (spec §9.2): their order and the page the panel opens on.

use std::time::Duration;

use notcho_core::presentation::{Plugin, Registry};
use notcho_protocol::manifest::{Category, Presentation};

fn page(id: &str, category: Category) -> Plugin {
    Plugin {
        id: id.into(),
        category,
        presentation: Presentation::OnDemand,
        has_page: true,
        may_alert: false,
    }
}

fn compact_only(id: &str, category: Category) -> Plugin {
    Plugin {
        has_page: false,
        ..page(id, category)
    }
}

fn registry(plugins: impl IntoIterator<Item = Plugin>) -> Registry {
    let mut registry = Registry::default();
    for plugin in plugins {
        registry.add(plugin);
    }
    registry
}

fn set_active(registry: &mut Registry, id: &str, on: bool) {
    registry.set_active(id, on, Duration::ZERO);
}

#[test]
fn zero_pages() {
    let registry = registry([compact_only("a", Category::Media)]);
    assert!(registry.pages().is_empty());
    assert_eq!(registry.opening_page(), None);
}

#[test]
fn one_page_is_the_opening_page_active_or_not() {
    let mut registry = registry([page("a", Category::Widget)]);
    assert_eq!(registry.pages(), ["a"]);
    assert_eq!(registry.opening_page(), Some("a"));
    set_active(&mut registry, "a", true);
    assert_eq!(registry.opening_page(), Some("a"));
}

#[test]
fn active_plugins_come_first_by_priority_then_inactive_ones_in_the_user_order() {
    let mut registry = registry([
        page("alert", Category::Alert),
        page("media", Category::Media),
        page("widget", Category::Widget),
        page("ambient", Category::Ambient),
        page("progress", Category::Progress),
    ]);
    registry.set_user_order(vec!["ambient".into(), "alert".into()]);
    set_active(&mut registry, "widget", true);
    set_active(&mut registry, "ambient", true);
    assert_eq!(
        registry.pages(),
        ["ambient", "widget", "alert", "media", "progress"]
    );
}

#[test]
fn plugins_without_an_expanded_component_have_no_page() {
    let mut registry = registry([
        compact_only("compact", Category::Media),
        page("page", Category::Widget),
    ]);
    set_active(&mut registry, "compact", true);
    assert_eq!(registry.pages(), ["page"]);
}

#[test]
fn the_panel_opens_on_the_compact_owners_page() {
    let mut registry = registry([
        page("media", Category::Media),
        page("widget", Category::Widget),
    ]);
    set_active(&mut registry, "widget", true);
    assert_eq!(registry.opening_page(), Some("widget"));
}

#[test]
fn without_an_owner_the_panel_opens_on_the_first_page() {
    let registry = registry([
        page("widget", Category::Widget),
        page("media", Category::Media),
    ]);
    assert_eq!(registry.opening_page(), Some("media"));
}

#[test]
fn an_owner_without_a_page_opens_the_panel_on_the_first_page() {
    let mut registry = registry([
        compact_only("owner", Category::Alert),
        page("active", Category::Ambient),
        page("inactive", Category::Media),
    ]);
    set_active(&mut registry, "owner", true);
    set_active(&mut registry, "active", true);
    assert_eq!(registry.opening_page(), Some("active"));
}

#[test]
fn the_visible_pages_plugin_becoming_inactive_keeps_its_page() {
    let mut registry = registry([
        page("media", Category::Media),
        page("widget", Category::Widget),
    ]);
    set_active(&mut registry, "widget", true);
    let visible = registry.opening_page().map(str::to_owned);
    assert_eq!(visible.as_deref(), Some("widget"));
    set_active(&mut registry, "widget", false);
    assert_eq!(
        registry.pages(),
        ["media", "widget"],
        "the order updates, and the visible page, named by its plugin, is still there"
    );
}

#[test]
fn a_page_added_while_open_takes_its_place_in_the_order() {
    let mut registry = registry([page("widget", Category::Widget)]);
    set_active(&mut registry, "widget", true);
    registry.add(page("media", Category::Media));
    assert_eq!(registry.pages(), ["widget", "media"]);
    set_active(&mut registry, "media", true);
    assert_eq!(registry.pages(), ["media", "widget"]);
}

#[test]
fn a_removed_plugins_page_goes() {
    let mut registry = registry([page("a", Category::Widget), page("b", Category::Widget)]);
    registry.remove("a");
    assert_eq!(registry.pages(), ["b"]);
}
