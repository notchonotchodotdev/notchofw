//! The notification-area icon's menu (spec §15.6, `NotchoHostKit`'s `AppMenu` as the full app has
//! it): one toggle per plugin, then the app's items.

use notcho_hostkit::app_menu::{CoreCommand, MenuItem};
use notcho_hostkit::app_mode::AppMode;
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::plugin_settings::InstalledPlugin;

fn plugin(id: &str, enabled: bool) -> InstalledPlugin {
    InstalledPlugin {
        id: id.to_owned(),
        name: format!("{id} name"),
        version: "1.0.0".to_owned(),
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

const APP: [MenuItem; 7] = [
    MenuItem::Settings,
    MenuItem::InstallPlugin,
    MenuItem::CheckForPluginUpdates,
    MenuItem::About,
    MenuItem::DeveloperMode(false),
    MenuItem::Separator,
    MenuItem::Quit,
];

#[test]
fn each_plugin_is_a_toggle_in_the_order_given_then_the_app_s_items() {
    let (a, b) = (
        plugin("com.example.a", true),
        plugin("com.example.b", false),
    );
    let items = MenuItem::items(Some(&[a.clone(), b.clone()]));
    let mut expected = vec![
        MenuItem::Plugin(a),
        MenuItem::Plugin(b),
        MenuItem::Separator,
    ];
    expected.extend(APP);
    assert_eq!(items, expected);
}

#[test]
fn no_plugins_says_so_and_an_unknown_list_leaves_the_section_out() {
    let mut none = vec![MenuItem::NoPlugins, MenuItem::Separator];
    none.extend(APP);
    assert_eq!(MenuItem::items(Some(&[])), none);
    assert_eq!(MenuItem::items(None), APP.to_vec());
}

#[test]
fn each_item_has_its_title() {
    let text = HostText::new(&[]);
    let titles: Vec<String> = [
        MenuItem::Plugin(plugin("com.example.a", true)),
        MenuItem::NoPlugins,
        MenuItem::Separator,
        MenuItem::Settings,
        MenuItem::InstallPlugin,
        MenuItem::CheckForPluginUpdates,
        MenuItem::About,
        MenuItem::DeveloperMode(true),
        MenuItem::Quit,
    ]
    .iter()
    .map(|item| item.title(&text))
    .collect();
    assert_eq!(
        titles,
        [
            "com.example.a name",
            "No Plugins Installed",
            "",
            "Settings…",
            "Install Plugin…",
            "Check for Plugin Updates…",
            "About notcho",
            "Developer Mode",
            "Quit notcho",
        ]
    );
}

#[test]
fn a_plugin_is_checked_while_enabled_and_choosing_it_toggles_it() {
    let on = MenuItem::Plugin(plugin("com.example.a", true));
    let off = MenuItem::Plugin(plugin("com.example.b", false));
    assert!(on.is_checked());
    assert!(!off.is_checked());
    assert!(!MenuItem::Settings.is_checked());
    assert_eq!(
        on.command(),
        Some(CoreCommand::Disable("com.example.a".into()))
    );
    assert_eq!(
        off.command(),
        Some(CoreCommand::Enable("com.example.b".into()))
    );
    assert_eq!(
        MenuItem::CheckForPluginUpdates.command(),
        Some(CoreCommand::CheckForUpdates)
    );
    for item in APP.into_iter().filter(|item| {
        !matches!(
            item,
            MenuItem::CheckForPluginUpdates | MenuItem::DeveloperMode(_)
        )
    }) {
        assert_eq!(item.command(), None, "the shell handles {item:?}");
    }
}

#[test]
fn only_no_plugins_installed_can_t_be_chosen() {
    assert!(!MenuItem::NoPlugins.is_enabled());
    assert!(MenuItem::Plugin(plugin("com.example.a", false)).is_enabled());
    for item in APP {
        assert!(item.is_enabled());
    }
}

#[test]
fn developer_mode_shows_the_setting_and_choosing_it_flips_it() {
    let items = MenuItem::items_in(None, &AppMode::Shared, true);
    assert_eq!(items[4], MenuItem::DeveloperMode(true), "before Quit");
    let (on, off) = (
        MenuItem::DeveloperMode(true),
        MenuItem::DeveloperMode(false),
    );
    assert!(on.is_checked());
    assert!(!off.is_checked());
    assert!(on.is_enabled());
    assert_eq!(on.command(), Some(CoreCommand::developer_connection(false)));
    assert_eq!(
        off.command(),
        Some(CoreCommand::SetSetting {
            key: "developerConnection".into(),
            value: "true".into(),
        })
    );
}
