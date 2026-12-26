//! The tray icon's menu as dbusmenu serves it (spec §15.6): notcho-hostkit's items with ids.

use notcho_hostkit::app_menu::MenuItem;
use notcho_hostkit::app_mode::AppMode;
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::plugin_settings::InstalledPlugin;
use notcho_linux::tray::{MenuEntry, chosen, entries};

fn plugin(name: &str, enabled: bool) -> InstalledPlugin {
    InstalledPlugin {
        id: "a".into(),
        name: name.into(),
        version: "1.0.0".into(),
        enabled,
        requested: Vec::new(),
        granted: Vec::new(),
        error: None,
        from: None,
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

#[test]
fn each_item_gets_its_place_as_id_after_the_root() {
    let text = HostText::new(&["en".to_owned()]);
    let items = vec![
        MenuItem::Plugin(plugin("my_timer", true)),
        MenuItem::Plugin(plugin("Clock", false)),
        MenuItem::Separator,
        MenuItem::NoPlugins,
        MenuItem::Quit,
    ];
    assert_eq!(
        entries(&items, &text, &AppMode::Shared),
        [
            entry(1, "my__timer", Some(true), true),
            entry(2, "Clock", Some(false), true),
            entry(3, "", None, true),
            entry(4, "No Plugins Installed", None, false),
            entry(5, "Quit notcho", None, true),
        ]
    );
    assert_eq!(chosen(&items, 5), Some(&MenuItem::Quit));
    assert_eq!(chosen(&items, 1), Some(&items[0]));
    assert_eq!(chosen(&items, 0), None, "the root");
    assert_eq!(chosen(&items, 6), None);
    assert_eq!(chosen(&items, -1), None);
    assert_eq!(chosen(&items, i32::MIN), None);
}

/// A standalone app's items carry its name (spec §15.8), its `_` doubled as any label's.
#[test]
fn a_standalone_app_s_items_carry_its_name() {
    let text = HostText::new(&["en".to_owned()]);
    let mode = AppMode::Single {
        name: "my_app".to_owned(),
        bundle_id: "com.example.app".to_owned(),
        plugin: "Plugins/a.notchoplugin".to_owned(),
        development: false,
    };
    assert_eq!(
        entries(&[MenuItem::Quit], &text, &mode),
        [entry(1, "Quit \u{2068}my__app\u{2069}", None, true)]
    );
}
