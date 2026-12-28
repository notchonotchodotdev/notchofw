//! A standalone app's tray menu and Settings on Windows and Linux (spec §15.8, `NotchoHostKit`'s
//! `AppMenu` and `PluginsSettingsModel` in single-app mode): its own name, no plugin manager, and
//! the other apps' plugins it hosts as `from <app>`.

use notcho_hostkit::app_menu::{CoreCommand, MenuItem};
use notcho_hostkit::app_mode::AppMode;
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::plugin_settings::{InstalledPlugin, PaneAction, RowKind, SettingsPane};

fn plugin(id: &str, from: Option<&str>) -> InstalledPlugin {
    InstalledPlugin {
        id: id.to_owned(),
        name: format!("{id} name"),
        version: "1.2.0".to_owned(),
        enabled: true,
        requested: vec!["storage".to_owned()],
        granted: Vec::new(),
        error: None,
        from: from.map(str::to_owned),
        revoked: false,
        blocked: false,
        license: None,
        trial_days: None,
        device: None,
    }
}

fn weather() -> AppMode {
    AppMode::Single {
        name: "Weather".to_owned(),
        bundle_id: "com.example.weather".to_owned(),
        plugin: "Plugins/com.example.weather-1.0.0.notchoplugin".to_owned(),
        version: None,
        development: false,
    }
}

const APP: [MenuItem; 4] = [
    MenuItem::Settings,
    MenuItem::About,
    MenuItem::Separator,
    MenuItem::Quit,
];

#[test]
fn the_core_s_list_says_which_app_a_guest_s_plugin_is_from() {
    let json = r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[],"granted":[],
        "error":null,"from":"Clock"}]"#;
    let list = InstalledPlugin::list(json).unwrap();
    assert_eq!(list[0].from.as_deref(), Some("Clock"));
    let bad = json.replace(r#""Clock""#, "3");
    assert_eq!(InstalledPlugin::list(&bad), None);
    let null = json.replace(r#""Clock""#, "null");
    assert_eq!(InstalledPlugin::list(&null).unwrap()[0].from, None);
}

#[test]
fn notcho_s_menu_is_unchanged() {
    let plugins = [plugin("a", None)];
    assert_eq!(
        MenuItem::items_in(Some(&plugins), &AppMode::Shared, false),
        MenuItem::items(Some(&plugins))
    );
}

#[test]
fn a_standalone_app_with_its_plugin_installed_has_no_plugin_section_nor_install() {
    let own = [plugin("com.example.weather", None)];
    assert_eq!(
        MenuItem::items_in(Some(&own), &weather(), true),
        APP.to_vec()
    );
    assert_eq!(
        MenuItem::items_in(None, &weather(), true),
        APP.to_vec(),
        "while the list isn't known"
    );
}

#[test]
fn a_standalone_app_whose_plugin_isnt_installed_offers_it_again() {
    let mut expected = vec![MenuItem::EnablePlugin, MenuItem::Separator];
    expected.extend(APP);
    assert_eq!(MenuItem::items_in(Some(&[]), &weather(), true), expected);
}

#[test]
fn a_standalone_host_toggles_the_other_apps_plugins_it_hosts() {
    let (own, guest) = (
        plugin("com.example.weather", None),
        plugin("b", Some("Clock")),
    );
    let mut expected = vec![MenuItem::Plugin(guest.clone()), MenuItem::Separator];
    expected.extend(APP);
    assert_eq!(
        MenuItem::items_in(Some(&[own, guest.clone()]), &weather(), true),
        expected
    );
    let mut declined = vec![
        MenuItem::EnablePlugin,
        MenuItem::Plugin(guest.clone()),
        MenuItem::Separator,
    ];
    declined.extend(APP);
    assert_eq!(
        MenuItem::items_in(Some(&[guest]), &weather(), true),
        declined,
        "its own was declined"
    );
}

#[test]
fn a_standalone_app_lists_its_own_plugin_while_disabled_so_it_can_be_enabled_again() {
    let mut own = plugin("com.example.weather", None);
    own.enabled = false;
    own.blocked = true;
    let guest = plugin("b", Some("Clock"));
    let mut expected = vec![
        MenuItem::Plugin(own.clone()),
        MenuItem::Plugin(guest.clone()),
        MenuItem::Separator,
    ];
    expected.extend(APP);
    assert_eq!(
        MenuItem::items_in(Some(&[own.clone(), guest]), &weather(), true),
        expected
    );
    assert_eq!(
        MenuItem::Plugin(own).command(),
        Some(CoreCommand::Enable("com.example.weather".to_owned()))
    );
}

#[test]
fn only_a_development_build_has_developer_mode_before_quit() {
    let mut development = weather();
    if let AppMode::Single { development: d, .. } = &mut development {
        *d = true;
    }
    let mut expected = APP.to_vec();
    expected.insert(2, MenuItem::DeveloperMode(true));
    assert_eq!(MenuItem::items_in(None, &development, true), expected);
    assert_eq!(MenuItem::items_in(None, &weather(), true), APP.to_vec());
}

#[test]
fn a_standalone_app_s_items_carry_its_name() {
    let text = HostText::new(&[]);
    let title = |item: MenuItem| item.title_in(&text, &weather());
    assert_eq!(
        title(MenuItem::EnablePlugin),
        "Enable \u{2068}Weather\u{2069}…"
    );
    assert_eq!(title(MenuItem::About), "About \u{2068}Weather\u{2069}");
    assert_eq!(title(MenuItem::Quit), "Quit \u{2068}Weather\u{2069}");
    assert_eq!(title(MenuItem::Settings), "Settings…");
    assert_eq!(
        MenuItem::About.title_in(&text, &AppMode::Shared),
        "About notcho"
    );
    assert_eq!(
        MenuItem::EnablePlugin.command(),
        None,
        "the shell offers it"
    );
    assert!(MenuItem::EnablePlugin.is_enabled());
}

#[test]
fn a_standalone_app_s_settings_show_its_one_plugin_without_uninstall() {
    let text = HostText::new(&[]);
    let pane = {
        let mut pane = SettingsPane::default();
        pane.set_plugins(vec![plugin("com.example.weather", None)]);
        pane
    };
    let rows = pane.rows_in(&text, &weather());
    let heading = rows
        .iter()
        .rposition(|r| r.kind == RowKind::Heading)
        .unwrap();
    assert_eq!(rows[heading].label, "Plugin");
    assert!(
        !rows
            .iter()
            .any(|r| matches!(r.kind, RowKind::Button(PaneAction::Uninstall(_)))),
        "no Uninstall"
    );
    assert!(rows.iter().any(|r| matches!(
        r.kind,
        RowKind::Check {
            action: PaneAction::Permission { .. },
            ..
        }
    )));
    assert_eq!(pane.rows_in(&text, &AppMode::Shared), pane.rows(&text));
}

#[test]
fn a_standalone_app_doesn_t_reorder_plugins() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    pane.set_plugins(vec![
        plugin("com.example.weather", None),
        plugin("com.example.other", None),
    ]);
    let moves = |mode: &AppMode| {
        pane.rows_in(&text, mode)
            .iter()
            .filter(|r| {
                matches!(
                    r.kind,
                    RowKind::Button(PaneAction::MoveUp(_) | PaneAction::MoveDown(_))
                )
            })
            .count()
    };
    assert_eq!(moves(&weather()), 0);
    assert_eq!(moves(&AppMode::Shared), 2);
}

#[test]
fn a_guest_s_plugin_says_its_app_and_lists_its_grants_read_only() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    let mut guest = plugin("b", Some("Clock"));
    guest.requested.push("openUrl".to_owned());
    guest.granted.push("openUrl".to_owned());
    pane.set_plugins(vec![guest]);
    for mode in [AppMode::Shared, weather()] {
        let rows = pane.rows_in(&text, &mode);
        let heading = rows
            .iter()
            .rposition(|r| r.kind == RowKind::Heading)
            .unwrap();
        let labels: Vec<(&RowKind, &str)> = rows[heading + 1..]
            .iter()
            .map(|r| (&r.kind, r.label.as_str()))
            .collect();
        assert_eq!(
            labels,
            [
                (
                    &RowKind::Check {
                        on: true,
                        action: PaneAction::Enabled("b".to_owned())
                    },
                    "b name"
                ),
                (&RowKind::Text, "b 1.2.0"),
                (
                    &RowKind::Text,
                    "from \u{2068}Clock\u{2069}: change its permissions there"
                ),
                (&RowKind::Text, "Open links"),
            ],
            "{mode:?}"
        );
    }
}
