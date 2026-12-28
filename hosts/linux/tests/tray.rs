//! The tray icon's menu as dbusmenu serves it (spec §15.6): notcho-hostkit's items with ids.

use notcho_hostkit::app_menu::MenuItem;
use notcho_hostkit::app_mode::AppMode;
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::plugin_settings::InstalledPlugin;
use notcho_linux::tray::{MenuEntry, chosen, entries};

fn plugin(id: &str, name: &str, enabled: bool) -> InstalledPlugin {
    InstalledPlugin {
        id: id.into(),
        name: name.into(),
        version: "1.0.0".into(),
        enabled,
        requested: Vec::new(),
        granted: Vec::new(),
        error: None,
        from: None,
        revoked: false,
        blocked: false,
        license: None,
        trial_days: None,
        device: None,
    }
}

fn entry(id: i32, label: &str, toggle: Option<bool>, enabled: bool) -> MenuEntry {
    MenuEntry {
        id,
        label: label.into(),
        separator: label.is_empty(),
        toggle,
        enabled,
    }
}

fn text() -> HostText {
    HostText::new(&["en".to_owned()])
}

/// The id dbusmenu shows `item` under in the menu of `items`.
fn id_of(items: &[MenuItem], item: &MenuItem) -> i32 {
    let at = items.iter().position(|i| i == item).expect("listed");
    entries(items, &text(), &AppMode::Shared)[at].id
}

#[test]
fn each_item_is_listed_with_its_label_and_how_it_shows() {
    let items = vec![
        MenuItem::Plugin(plugin("a", "my_timer", true)),
        MenuItem::Plugin(plugin("b", "Clock", false)),
        MenuItem::Separator,
        MenuItem::NoPlugins,
        MenuItem::DeveloperMode(true),
        MenuItem::Quit,
    ];
    let shown: Vec<_> = entries(&items, &text(), &AppMode::Shared)
        .into_iter()
        .map(|e| (e.label, e.separator, e.toggle, e.enabled))
        .collect();
    assert_eq!(
        shown,
        [
            ("my__timer".to_owned(), false, Some(true), true),
            ("Clock".to_owned(), false, Some(false), true),
            (String::new(), true, None, true),
            ("No Plugins Installed".to_owned(), false, None, false),
            ("Developer Mode".to_owned(), false, Some(true), true),
            ("Quit notcho".to_owned(), false, None, true),
        ]
    );
}

/// Each id is unique, above the root's 0, and an item keeps it while the menu changes around it,
/// so a click sent before a change still names the item clicked.
#[test]
fn each_item_keeps_one_id_of_its_own_while_the_menu_changes() {
    let every = vec![
        MenuItem::Plugin(plugin("a", "A", true)),
        MenuItem::Plugin(plugin("b", "B", true)),
        MenuItem::NoPlugins,
        MenuItem::Separator,
        MenuItem::Settings,
        MenuItem::InstallPlugin,
        MenuItem::CheckForPluginUpdates,
        MenuItem::EnablePlugin,
        MenuItem::About,
        MenuItem::DeveloperMode(false),
        MenuItem::Separator,
        MenuItem::Quit,
    ];
    let mut ids: Vec<i32> = entries(&every, &text(), &AppMode::Shared)
        .iter()
        .map(|e| e.id)
        .collect();
    assert!(ids.iter().all(|id| *id > 0), "{ids:?}");
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), every.len(), "unique");

    let b = MenuItem::Plugin(plugin("b", "B", true));
    let before = vec![b.clone(), MenuItem::Separator, MenuItem::Quit];
    let after = vec![
        MenuItem::Plugin(plugin("c", "C", true)),
        MenuItem::Plugin(plugin("b", "B", false)),
        MenuItem::Separator,
        MenuItem::Settings,
        MenuItem::Quit,
    ];
    assert_eq!(
        chosen(&after, id_of(&before, &b)),
        Some(&after[1]),
        "the plugin clicked, as it is now"
    );
    assert_eq!(
        chosen(&after, id_of(&before, &MenuItem::Quit)),
        Some(&MenuItem::Quit)
    );
    assert_eq!(
        id_of(&before, &MenuItem::Quit),
        id_of(&after, &MenuItem::Quit)
    );
    let developer = |on| vec![MenuItem::DeveloperMode(on), MenuItem::Quit];
    assert_eq!(
        chosen(
            &developer(false),
            id_of(&developer(true), &MenuItem::DeveloperMode(true))
        ),
        Some(&MenuItem::DeveloperMode(false)),
        "Developer Mode, as it is now"
    );
}

#[test]
fn a_click_on_an_item_gone_disabled_or_a_separator_chooses_nothing() {
    let a = MenuItem::Plugin(plugin("a", "A", true));
    let with_a = vec![a.clone(), MenuItem::Separator, MenuItem::Quit];
    let without = vec![MenuItem::NoPlugins, MenuItem::Separator, MenuItem::Quit];
    assert_eq!(chosen(&without, id_of(&with_a, &a)), None, "gone");
    assert_eq!(
        chosen(&without, id_of(&without, &MenuItem::NoPlugins)),
        None,
        "disabled"
    );
    assert_eq!(
        chosen(&without, id_of(&without, &MenuItem::Separator)),
        None
    );
    assert_eq!(chosen(&without, 0), None, "the root");
    assert_eq!(chosen(&without, -1), None);
    assert_eq!(chosen(&without, i32::MIN), None);
    assert_eq!(chosen(&without, i32::MAX), None);
    assert_eq!(chosen(&with_a, id_of(&with_a, &a)), Some(&a));
}

/// A standalone app's items carry its name (spec §15.8), its `_` doubled as any label's.
#[test]
fn a_standalone_app_s_items_carry_its_name() {
    let mode = AppMode::Single {
        name: "my_app".to_owned(),
        bundle_id: "com.example.app".to_owned(),
        plugin: "Plugins/a.notchoplugin".to_owned(),
        version: None,
        development: false,
    };
    assert_eq!(
        entries(&[MenuItem::Quit], &text(), &mode),
        [entry(
            id_of(&[MenuItem::Quit], &MenuItem::Quit),
            "Quit \u{2068}my__app\u{2069}",
            None,
            true
        )]
    );
}
