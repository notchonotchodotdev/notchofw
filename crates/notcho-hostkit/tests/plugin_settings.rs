//! Settings as the Windows and Linux hosts lay it out (spec §15.6, `NotchoHostKit`'s
//! `PluginsSettingsModel`): General's hide in full screen, then the plugins the core last reported,
//! each with its toggle, permissions, last error with Re-enable, and Uninstall… asking first.

use notcho_hostkit::app_menu::CoreCommand;
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::plugin_settings::{InstalledPlugin, PaneAction, Row, RowKind, SettingsPane};
use notcho_hostkit::settings::{DisplayChoice, HostSettings};
use notcho_protocol::event::Modifiers;
use notcho_protocol::geometry::DisplayId;

const ISOLATED: fn(&str) -> String = |text| format!("\u{2068}{text}\u{2069}");

fn plugin(id: &str, enabled: bool, requested: &[&str], granted: &[&str]) -> InstalledPlugin {
    let names = |list: &[&str]| list.iter().map(|&p| p.to_owned()).collect();
    InstalledPlugin {
        id: id.to_owned(),
        name: format!("{id} name"),
        version: "1.2.0".to_owned(),
        enabled,
        requested: names(requested),
        granted: names(granted),
        error: None,
        from: None,
        revoked: false,
        blocked: false,
        license: None,
        trial_days: None,
        device: None,
    }
}

fn pane(plugins: Vec<InstalledPlugin>) -> SettingsPane {
    let mut pane = SettingsPane::default();
    pane.set_plugins(plugins);
    pane
}

#[test]
fn the_core_s_list_parses_highest_priority_first() {
    let json = r#"[
        {"id":"com.example.a","name":"A","version":"1.0.0","enabled":true,
         "requested":["storage","network"],"granted":["storage"],"error":null},
        {"id":"com.example.b","name":"B","version":"","enabled":false,
         "requested":[],"granted":[],"error":"it crashed","from":"Guest"}
    ]"#;
    let list = InstalledPlugin::list(json).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0], {
        let mut a = plugin("com.example.a", true, &["storage", "network"], &["storage"]);
        (a.name, a.version) = ("A".into(), "1.0.0".into());
        a
    });
    assert_eq!(list[1].error.as_deref(), Some("it crashed"));
    assert!(!list[1].revoked, "an older core's list leaves it out");
    let revoked = r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[],"granted":[],"revoked":true}]"#;
    assert!(InstalledPlugin::list(revoked).unwrap()[0].revoked);
    assert!(
        !list[1].blocked && list[1].license.is_none(),
        "an older core's list leaves them out"
    );
    let flagged = r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[],"granted":[],"blocked":true,"license":"trial","trialDays":3}]"#;
    let [flagged] = InstalledPlugin::list(flagged).unwrap().try_into().unwrap();
    assert!(flagged.blocked);
    assert_eq!(flagged.license.as_deref(), Some("trial"));
    assert_eq!(flagged.trial_days, Some(3));
    assert_eq!(list[1].trial_days, None);
    assert_eq!(
        list[1].device, None,
        "a free plugin, or an older core's list"
    );
    let paid = r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[],"granted":[],"license":"missing","device":"3475 0f98 bd59 fcfc"}]"#;
    let [paid] = InstalledPlugin::list(paid).unwrap().try_into().unwrap();
    assert_eq!(paid.device.as_deref(), Some("3475 0f98 bd59 fcfc"));
    assert_eq!(InstalledPlugin::list("[]"), Some(Vec::new()));
}

#[test]
fn a_list_that_doesn_t_parse_is_none() {
    for json in [
        "not json",
        "{}",
        r#"[{"id":"a"}]"#,
        r#"[{"id":"a","name":"A","version":"1","enabled":"yes","requested":[],"granted":[]}]"#,
        r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[1],"granted":[]}]"#,
        r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[],"granted":[],"error":3}]"#,
        r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[],"granted":[],"revoked":"yes"}]"#,
        r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[],"granted":[],"blocked":"yes"}]"#,
        r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[],"granted":[],"license":1}]"#,
        r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[],"granted":[],"trialDays":"3"}]"#,
        r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[],"granted":[],"trialDays":65536}]"#,
        r#"[{"id":"a","name":"A","version":"1","enabled":true,"requested":[],"granted":[],"device":1}]"#,
    ] {
        assert_eq!(InstalledPlugin::list(json), None, "{json}");
    }
}

/// The rows under the plugins' heading, the last one.
fn plugin_part(rows: &[Row]) -> &[Row] {
    let heading = rows
        .iter()
        .rposition(|r| r.kind == RowKind::Heading)
        .unwrap();
    &rows[heading + 1..]
}

fn kinds(rows: &[Row]) -> Vec<(&RowKind, &str, bool)> {
    rows.iter()
        .map(|r| (&r.kind, r.label.as_str(), r.indent))
        .collect()
}

#[test]
fn general_comes_first_then_the_plugins_while_loading() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    assert_eq!(pane.plugins(), None);
    let check = RowKind::Check {
        on: true,
        action: PaneAction::HideInFullScreen,
    };
    let rows = pane.rows(&text);
    assert_eq!(kinds(&rows[..1]), [(&RowKind::Heading, "General", false)]);
    assert_eq!(
        kinds(&rows[rows.len() - 3..]),
        [
            (&check, "Hide in full screen", false),
            (&RowKind::Heading, "Plugins", false),
            (&RowKind::Text, "Loading plugins…", false),
        ]
    );
    pane.set_settings(&HostSettings::from_json(r#"{"hideInFullScreen":false}"#).unwrap());
    let off = RowKind::Check {
        on: false,
        action: PaneAction::HideInFullScreen,
    };
    let rows = pane.rows(&text);
    assert_eq!(rows[rows.len() - 3].kind, off);
    pane.set_plugins(Vec::new());
    assert_eq!(pane.plugins(), Some(&[][..]));
    assert_eq!(
        plugin_part(&pane.rows(&text))[0].label,
        "No plugins installed"
    );
}

#[test]
fn each_plugin_has_its_toggle_permissions_and_uninstall() {
    let text = HostText::new(&[]);
    let a = plugin("com.example.a", true, &["storage", "openUrl"], &["openUrl"]);
    let pane = pane(vec![a]);
    let id = || "com.example.a".to_owned();
    let permission = |p: &str| PaneAction::Permission {
        plugin: id(),
        permission: p.to_owned(),
    };
    let rows = pane.rows(&text);
    let expected = [
        (
            RowKind::Check {
                on: true,
                action: PaneAction::Enabled(id()),
            },
            "com.example.a name",
            false,
        ),
        (RowKind::Text, "com.example.a 1.2.0", true),
        (
            RowKind::Check {
                on: false,
                action: permission("storage"),
            },
            "Keep its own data",
            true,
        ),
        (
            RowKind::Check {
                on: true,
                action: permission("openUrl"),
            },
            "Open links",
            true,
        ),
        (
            RowKind::Button(PaneAction::Uninstall(id())),
            "Uninstall…",
            true,
        ),
    ];
    let got: Vec<_> = plugin_part(&rows)
        .iter()
        .map(|r| (r.kind.clone(), r.label.as_str(), r.indent))
        .collect();
    assert_eq!(got, expected);
}

#[test]
fn a_plugin_s_last_error_shows_with_re_enable() {
    let text = HostText::new(&[]);
    let mut a = plugin("com.example.a", false, &[], &[]);
    a.error = Some("it crashed 3 times".into());
    let rows = pane(vec![a]).rows(&text);
    let id = "com.example.a".to_owned();
    assert_eq!(
        kinds(&plugin_part(&rows)[2..4]),
        [
            (&RowKind::Error, "it crashed 3 times", true),
            (&RowKind::Button(PaneAction::Enabled(id)), "Re-enable", true),
        ]
    );
}

const REVOKED: &str = "The key that signed it was revoked, so it may not be what its developer made. Uninstall it unless you trust this copy.";

#[test]
fn a_plugin_whose_key_was_revoked_is_flagged_above_uninstall() {
    let text = HostText::new(&[]);
    let mut a = plugin("com.example.a", true, &[], &[]);
    a.revoked = true;
    let rows = pane(vec![a.clone()]).rows(&text);
    let id = "com.example.a".to_owned();
    assert_eq!(
        kinds(&plugin_part(&rows)[2..]),
        [
            (&RowKind::Error, REVOKED, true),
            (
                &RowKind::Button(PaneAction::Uninstall(id)),
                "Uninstall…",
                true
            ),
        ]
    );
    // A guest's plugin is flagged too; its app uninstalls it.
    a.from = Some("Guest".into());
    let rows = pane(vec![a]).rows(&text);
    assert_eq!(
        kinds(&rows[rows.len() - 1..]),
        [(&RowKind::Error, REVOKED, true)]
    );
}

const BLOCKED: &str = "The marketplace blocked this version. Update it, or uninstall it.";

#[test]
fn a_plugin_at_a_blocked_version_is_flagged_above_uninstall() {
    let text = HostText::new(&[]);
    let mut a = plugin("com.example.a", true, &[], &[]);
    (a.revoked, a.blocked) = (true, true);
    let rows = pane(vec![a]).rows(&text);
    let id = "com.example.a".to_owned();
    assert_eq!(
        kinds(&plugin_part(&rows)[2..]),
        [
            (&RowKind::Error, REVOKED, true),
            (&RowKind::Error, BLOCKED, true),
            (
                &RowKind::Button(PaneAction::Uninstall(id)),
                "Uninstall…",
                true
            ),
        ]
    );
}

#[test]
fn a_paid_plugin_shows_its_license_a_note_while_it_runs_else_an_error() {
    let text = HostText::new(&[]);
    for (state, kind, label) in [
        ("trial", RowKind::Text, "Trial"),
        ("licensed", RowKind::Text, "Licensed"),
        (
            "grace",
            RowKind::Text,
            "Licensed; the subscription's renewal is pending",
        ),
        (
            "missing",
            RowKind::Error,
            "Needs a license: there is none on this device",
        ),
        ("expired", RowKind::Error, "Its license has expired"),
        ("revoked", RowKind::Error, "Its license was revoked"),
        (
            "wrong-device",
            RowKind::Error,
            "Its license is for another device",
        ),
        (
            "out-of-range",
            RowKind::Error,
            "Its license doesn't cover this version",
        ),
        ("invalid", RowKind::Error, "Its license isn't valid"),
    ] {
        let mut a = plugin("com.example.a", true, &[], &[]);
        a.license = Some(state.to_owned());
        let rows = pane(vec![a]).rows(&text);
        assert_eq!(
            kinds(&plugin_part(&rows)[2..3]),
            [(&kind, label, true)],
            "{state}"
        );
        // The buy state offers Buy… and Restore Purchase…; a license that runs, neither.
        let id = "com.example.a".to_owned();
        let buttons = [
            RowKind::Button(PaneAction::BuyLicense(id.clone())),
            RowKind::Button(PaneAction::RestoreLicense(id)),
        ];
        let next = &plugin_part(&rows)[3..];
        if kind == RowKind::Error {
            assert_eq!(
                kinds(&next[..2]),
                [
                    (&buttons[0], "Buy…", true),
                    (&buttons[1], "Restore Purchase…", true)
                ],
                "{state}"
            );
        } else {
            assert_eq!(next.len(), 1, "{state}: Uninstall… only");
        }
    }
    // A trial says how many days it has left.
    let mut a = plugin("com.example.a", true, &[], &[]);
    a.license = Some("trial".to_owned());
    for (days, label) in [(1, "Trial: 1 day left"), (6, "Trial: 6 days left")] {
        a.trial_days = Some(days);
        let rows = pane(vec![a.clone()]).rows(&text);
        let shown = plugin_part(&rows)[2]
            .label
            .replace(['\u{2068}', '\u{2069}'], "");
        assert_eq!(shown, label);
    }
    // A state a newer core names shows nothing.
    let mut a = plugin("com.example.a", true, &[], &[]);
    a.license = Some("pending".to_owned());
    let rows = pane(vec![a]).rows(&text);
    assert_eq!(plugin_part(&rows).len(), 3, "toggle, detail and Uninstall…");
}

#[test]
fn a_paid_plugin_shows_its_device_s_fingerprint_as_the_buy_and_restore_pages_do() {
    // NOT-543: a buy or restore link crafted with another device's key shows on its page.
    let text = HostText::new(&[]);
    let mut a = plugin("com.example.a", true, &[], &[]);
    (a.license, a.device) = (Some("missing".into()), Some("3475 0f98 bd59 fcfc".into()));
    let rows = pane(vec![a]).rows(&text);
    let shown = format!("This device: {}", ISOLATED("3475 0f98 bd59 fcfc"));
    assert_eq!(
        kinds(&plugin_part(&rows)[3..5]),
        [
            (&RowKind::Text, shown.as_str(), true),
            (
                &RowKind::Button(PaneAction::BuyLicense("com.example.a".into())),
                "Buy…",
                true
            ),
        ]
    );
    // A state a newer core names shows no device either.
    let mut a = plugin("com.example.a", true, &[], &[]);
    (a.license, a.device) = (Some("pending".into()), Some("3475 0f98 bd59 fcfc".into()));
    let rows = pane(vec![a]).rows(&text);
    assert_eq!(plugin_part(&rows).len(), 3, "toggle, detail and Uninstall…");
}

#[test]
fn each_action_asks_the_core_for_its_change() {
    let a = plugin(
        "com.example.a",
        true,
        &["storage", "network", "openUrl"],
        &["openUrl"],
    );
    let b = plugin("com.example.b", false, &[], &[]);
    let mut pane = pane(vec![a, b]);
    let id = |s: &str| s.to_owned();
    assert_eq!(
        pane.act(&PaneAction::HideInFullScreen),
        Some(CoreCommand::SetSetting {
            key: id("hideInFullScreen"),
            value: id("false"),
        })
    );
    pane.set_settings(&HostSettings::from_json(r#"{"hideInFullScreen":false}"#).unwrap());
    assert_eq!(
        pane.act(&PaneAction::HideInFullScreen),
        Some(CoreCommand::SetSetting {
            key: id("hideInFullScreen"),
            value: id("true"),
        })
    );
    assert_eq!(
        pane.act(&PaneAction::Enabled(id("com.example.a"))),
        Some(CoreCommand::Disable(id("com.example.a")))
    );
    assert_eq!(
        pane.act(&PaneAction::Enabled(id("com.example.b"))),
        Some(CoreCommand::Enable(id("com.example.b")))
    );
    // The whole granted set, in the requested order.
    let mut grant = |permission: &str| {
        pane.act(&PaneAction::Permission {
            plugin: id("com.example.a"),
            permission: id(permission),
        })
    };
    assert_eq!(
        grant("storage"),
        Some(CoreCommand::Grant {
            plugin: id("com.example.a"),
            permissions: vec![id("storage"), id("openUrl")],
        })
    );
    assert_eq!(
        grant("openUrl"),
        Some(CoreCommand::Grant {
            plugin: id("com.example.a"),
            permissions: Vec::new(),
        })
    );
    assert_eq!(
        pane.act(&PaneAction::BuyLicense(id("com.example.a"))),
        Some(CoreCommand::OpenLicense {
            plugin: id("com.example.a"),
            restore: false,
        })
    );
    assert_eq!(
        pane.act(&PaneAction::RestoreLicense(id("com.example.a"))),
        Some(CoreCommand::OpenLicense {
            plugin: id("com.example.a"),
            restore: true,
        })
    );
}

#[test]
fn an_action_on_a_plugin_no_longer_listed_does_nothing() {
    let mut pane = pane(vec![plugin("com.example.a", true, &["storage"], &[])]);
    let gone = "com.example.gone".to_owned();
    assert_eq!(pane.act(&PaneAction::Enabled(gone.clone())), None);
    let permission = PaneAction::Permission {
        plugin: gone.clone(),
        permission: "storage".into(),
    };
    assert_eq!(pane.act(&permission), None);
    assert_eq!(pane.act(&PaneAction::Uninstall(gone)), None);
    assert_eq!(pane.uninstalling(), None);
    assert_eq!(
        SettingsPane::default().act(&PaneAction::Enabled("x.y.z".into())),
        None
    );
}

#[test]
fn uninstall_asks_first_and_runs_on_confirmation() {
    let text = HostText::new(&[]);
    let a = plugin("com.example.a", true, &[], &[]);
    let mut pane = pane(vec![a.clone()]);
    assert_eq!(pane.uninstall_question(&text), None);
    assert_eq!(
        pane.act(&PaneAction::Uninstall("com.example.a".into())),
        None
    );
    assert_eq!(pane.uninstalling(), Some(&a));
    assert_eq!(
        pane.uninstall_question(&text),
        Some(format!("Uninstall {}?", ISOLATED("com.example.a name")))
    );
    assert_eq!(
        pane.confirm_uninstall(),
        Some(CoreCommand::Uninstall("com.example.a".into()))
    );
    assert_eq!(pane.uninstalling(), None);
    assert_eq!(pane.confirm_uninstall(), None, "asked once");
}

#[test]
fn a_cancelled_uninstall_does_nothing() {
    let mut pane = pane(vec![plugin("com.example.a", true, &[], &[])]);
    pane.act(&PaneAction::Uninstall("com.example.a".into()));
    pane.cancel_uninstall();
    assert_eq!(pane.confirm_uninstall(), None);
}

#[test]
fn the_question_goes_away_if_the_plugin_does() {
    let a = plugin("com.example.a", true, &[], &[]);
    let b = plugin("com.example.b", true, &[], &[]);
    let mut pane = pane(vec![a.clone(), b.clone()]);
    pane.act(&PaneAction::Uninstall("com.example.a".into()));
    pane.set_plugins(vec![b.clone(), a]);
    assert!(pane.uninstalling().is_some(), "still listed");
    pane.set_plugins(vec![b]);
    assert_eq!(pane.confirm_uninstall(), None);
}

fn moves(rows: &[Row]) -> Vec<(PaneAction, &str)> {
    rows.iter()
        .filter_map(|r| match &r.kind {
            RowKind::Button(action @ (PaneAction::MoveUp(_) | PaneAction::MoveDown(_))) => {
                assert!(r.indent, "under its plugin");
                Some((action.clone(), r.label.as_str()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn each_plugin_moves_up_or_down_where_it_can() {
    let text = HostText::new(&[]);
    let [a, b, c] =
        ["com.example.a", "com.example.b", "com.example.c"].map(|id| plugin(id, true, &[], &[]));
    let id = |s: &str| s.to_owned();
    assert_eq!(
        moves(&pane(vec![a.clone(), b.clone(), c]).rows(&text)),
        [
            (PaneAction::MoveDown(id("com.example.a")), "Move down"),
            (PaneAction::MoveUp(id("com.example.b")), "Move up"),
            (PaneAction::MoveDown(id("com.example.b")), "Move down"),
            (PaneAction::MoveUp(id("com.example.c")), "Move up"),
        ]
    );
    assert_eq!(moves(&pane(vec![a.clone()]).rows(&text)), [], "one alone");
    // Before Uninstall…, which stays last.
    let rows = pane(vec![a, b]).rows(&text);
    assert_eq!(
        plugin_part(&rows)[2].kind,
        RowKind::Button(PaneAction::MoveDown(id("com.example.a")))
    );
    assert_eq!(
        plugin_part(&rows)[3].kind,
        RowKind::Button(PaneAction::Uninstall(id("com.example.a")))
    );
}

/// A screen reader hears which plugin a move moves, as the buttons only say Move up or down.
#[test]
fn a_move_names_its_plugin_to_a_screen_reader() {
    let text = HostText::new(&[]);
    let [a, b] = ["com.example.a", "com.example.b"].map(|id| plugin(id, true, &[], &[]));
    let named: Vec<_> = pane(vec![a, b])
        .rows(&text)
        .into_iter()
        .filter(|r| r.kind != RowKind::Heading)
        .filter_map(|r| r.accessible_label)
        .collect();
    assert_eq!(
        named,
        [
            "Move \u{2068}com.example.a name\u{2069} down",
            "Move \u{2068}com.example.b name\u{2069} up",
        ]
    );
}

#[test]
fn a_move_shows_at_once_and_sends_the_whole_order() {
    let [a, b, c] = ["com.example.a", "com.example.b", "com.example.\"c\""]
        .map(|id| plugin(id, true, &[], &[]));
    let mut pane = pane(vec![a.clone(), b.clone(), c.clone()]);
    let order = |value: &str| {
        Some(CoreCommand::SetSetting {
            key: "priorityOrder".into(),
            value: value.into(),
        })
    };
    assert_eq!(
        pane.act(&PaneAction::MoveUp("com.example.b".into())),
        order(r#"["com.example.b","com.example.a","com.example.\"c\""]"#)
    );
    assert_eq!(pane.plugins(), Some(&[b.clone(), a.clone(), c.clone()][..]));
    assert_eq!(
        pane.act(&PaneAction::MoveDown("com.example.a".into())),
        order(r#"["com.example.b","com.example.\"c\"","com.example.a"]"#)
    );
    assert_eq!(pane.plugins(), Some(&[b, c, a][..]));
}

#[test]
fn a_move_past_either_end_or_of_a_plugin_not_listed_does_nothing() {
    let [a, b] = ["com.example.a", "com.example.b"].map(|id| plugin(id, true, &[], &[]));
    let mut pane = pane(vec![a.clone(), b.clone()]);
    for action in [
        PaneAction::MoveUp("com.example.a".into()),
        PaneAction::MoveDown("com.example.b".into()),
        PaneAction::MoveUp("com.example.gone".into()),
        PaneAction::MoveDown("com.example.gone".into()),
    ] {
        assert_eq!(pane.act(&action), None, "{action:?}");
    }
    assert_eq!(pane.plugins(), Some(&[a, b][..]));
    assert_eq!(
        SettingsPane::default().act(&PaneAction::MoveUp("x.y.z".into())),
        None
    );
}

fn general(rows: &[Row]) -> Vec<(&RowKind, &str, bool)> {
    let plugins = rows
        .iter()
        .rposition(|r| r.kind == RowKind::Heading)
        .unwrap();
    kinds(&rows[1..plugins])
}

fn display(choice: DisplayChoice) -> PaneAction {
    PaneAction::Display(choice)
}

#[test]
fn general_offers_each_display_ticking_the_chosen_one() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    pane.set_displays(vec![
        DisplayId::new("eDP-1").unwrap(),
        DisplayId::new("HDMI-1").unwrap(),
    ]);
    let check = |on: bool, choice: DisplayChoice| RowKind::Check {
        on,
        action: display(choice),
    };
    let id = |s: &str| DisplayChoice::Id(DisplayId::new(s).unwrap());
    let rows = pane.rows(&text);
    assert_eq!(
        general(&rows)[..6],
        [
            (&RowKind::Text, "Display", false),
            (
                &check(true, DisplayChoice::BuiltIn),
                "Built-in display",
                true
            ),
            (&check(false, DisplayChoice::Main), "Main display", true),
            (&check(false, DisplayChoice::All), "All displays", true),
            (&check(false, id("eDP-1")), "eDP-1", true),
            (&check(false, id("HDMI-1")), "HDMI-1", true),
        ]
    );
    pane.set_settings(&HostSettings::from_json(r#"{"display":{"id":"HDMI-1"}}"#).unwrap());
    let rows = pane.rows(&text);
    assert_eq!(general(&rows)[1].0, &check(false, DisplayChoice::BuiltIn));
    assert_eq!(general(&rows)[5].0, &check(true, id("HDMI-1")));
}

#[test]
fn a_chosen_display_not_connected_still_shows() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    pane.set_displays(vec![DisplayId::new("eDP-1").unwrap()]);
    pane.set_settings(&HostSettings::from_json(r#"{"display":{"id":"DP-2"}}"#).unwrap());
    let rows = pane.rows(&text);
    let gone = DisplayChoice::Id(DisplayId::new("DP-2").unwrap());
    let label = format!("{} (not connected)", ISOLATED("DP-2"));
    assert_eq!(
        general(&rows)[5],
        (
            &RowKind::Check {
                on: true,
                action: display(gone)
            },
            label.as_str(),
            true
        )
    );
    assert_eq!(general(&rows)[6].0, &RowKind::Text, "compact width next");
}

#[test]
fn compact_width_steps_within_its_range() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    let width = |pane: &SettingsPane| {
        let rows = pane.rows(&text);
        let at = rows
            .iter()
            .position(|r| r.label.starts_with("Compact width"))
            .unwrap();
        let mut got = vec![rows[at].label.clone()];
        got.extend(
            rows[at + 1..]
                .iter()
                .take_while(|r| matches!(r.kind, RowKind::Button(_)))
                .map(|r| r.label.clone()),
        );
        got
    };
    let pt = |w: &str| format!("Compact width: {} pt", ISOLATED(w));
    assert_eq!(width(&pane), [pt("120"), "Narrower".into()], "the default");
    pane.set_settings(&HostSettings::from_json(r#"{"compactWidth":24}"#).unwrap());
    assert_eq!(width(&pane), [pt("24"), "Wider".into()]);
    pane.set_settings(&HostSettings::from_json(r#"{"compactWidth":60.5}"#).unwrap());
    assert_eq!(
        width(&pane),
        [pt("60.5"), "Narrower".into(), "Wider".into()]
    );
}

#[test]
fn display_and_width_changes_go_to_the_core() {
    let set = |key: &str, value: &str| {
        Some(CoreCommand::SetSetting {
            key: key.into(),
            value: value.into(),
        })
    };
    let mut pane = SettingsPane::default();
    assert_eq!(
        pane.act(&display(DisplayChoice::Main)),
        set("display", r#""main""#)
    );
    let id = DisplayChoice::Id(DisplayId::new("HDMI-\"1\"").unwrap());
    assert_eq!(
        pane.act(&display(id)),
        set("display", r#"{"id":"HDMI-\"1\""}"#)
    );
    // Stepped, and held inside 24–120 pt.
    assert_eq!(
        pane.act(&PaneAction::Narrower),
        set("compactWidth", "112.0")
    );
    assert_eq!(pane.act(&PaneAction::Wider), set("compactWidth", "120.0"));
    pane.set_settings(&HostSettings::from_json(r#"{"compactWidth":28}"#).unwrap());
    assert_eq!(pane.act(&PaneAction::Narrower), set("compactWidth", "24.0"));
    assert_eq!(pane.act(&PaneAction::Wider), set("compactWidth", "36.0"));
}

/// The hotkey's rows: its name, the recorder's button, and its problem if any.
fn hotkey_rows(rows: &[Row]) -> Vec<(&RowKind, &str, bool)> {
    let at = rows
        .iter()
        .position(|r| r.label.starts_with("Hotkey"))
        .unwrap();
    let end = rows[at + 1..]
        .iter()
        .position(|r| !r.indent)
        .map_or(rows.len(), |n| at + 1 + n);
    kinds(&rows[at..end])
}

fn modifiers(control: bool, option: bool, shift: bool, command: bool) -> Modifiers {
    Modifiers {
        control,
        option,
        shift,
        command,
    }
}

#[test]
fn the_hotkey_shows_only_once_the_host_names_it() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    let hotkey = |pane: &SettingsPane| {
        pane.rows(&text).iter().any(|r| {
            r.label.starts_with("Hotkey") || r.kind == RowKind::Button(PaneAction::RecordHotkey)
        })
    };
    assert!(!hotkey(&pane), "a host without the recorder");
    pane.set_hotkey_problem(Some("taken".into()));
    assert!(!hotkey(&pane));
    pane.set_hotkey_name(None);
    assert!(hotkey(&pane));
}

#[test]
fn the_hotkey_shows_by_the_name_the_host_gives_it_with_its_recorder() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    pane.set_hotkey_name(None);
    let record = RowKind::Button(PaneAction::RecordHotkey);
    assert_eq!(
        hotkey_rows(&pane.rows(&text)),
        [
            (&RowKind::Text, "Hotkey: none", false),
            (&record, "Record Hotkey…", true),
        ]
    );
    pane.set_hotkey_name(Some("Ctrl+Alt+N".into()));
    let name = format!("Hotkey: {}", ISOLATED("Ctrl+Alt+N"));
    assert_eq!(hotkey_rows(&pane.rows(&text))[0].1, name);
    // Right after the display choices.
    let rows = pane.rows(&text);
    let at = rows.iter().position(|r| r.label == name).unwrap();
    assert!(matches!(
        rows[at - 1].kind,
        RowKind::Check {
            action: PaneAction::Display(_),
            ..
        }
    ));
}

#[test]
fn recording_waits_for_a_key_and_sends_it_as_the_hotkey() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    pane.set_hotkey_name(None);
    assert!(!pane.recording());
    assert_eq!(
        pane.record("K", modifiers(true, false, false, false)),
        None,
        "not recording"
    );
    assert_eq!(pane.act(&PaneAction::RecordHotkey), None);
    assert!(pane.recording());
    assert_eq!(
        hotkey_rows(&pane.rows(&text))[1],
        (
            &RowKind::Button(PaneAction::RecordHotkey),
            "Press the new hotkey, or Esc",
            true
        )
    );
    assert_eq!(
        pane.record("k", modifiers(true, false, true, true)),
        Some(CoreCommand::SetSetting {
            key: "hotkey".into(),
            value: r#"{"key":"K","modifiers":["control","shift","command"]}"#.into(),
        })
    );
    assert!(!pane.recording());
    pane.act(&PaneAction::RecordHotkey);
    assert_eq!(
        pane.record("F13", Modifiers::default()),
        Some(CoreCommand::SetSetting {
            key: "hotkey".into(),
            value: r#"{"key":"F13","modifiers":[]}"#.into(),
        })
    );
}

#[test]
fn pressing_record_again_or_cancelling_stops_recording() {
    let mut pane = SettingsPane::default();
    pane.set_hotkey_name(None);
    pane.act(&PaneAction::RecordHotkey);
    pane.act(&PaneAction::RecordHotkey);
    assert!(!pane.recording());
    pane.act(&PaneAction::RecordHotkey);
    pane.cancel_recording();
    assert!(!pane.recording());
    assert_eq!(pane.record("K", modifiers(true, false, false, false)), None);
}

#[test]
fn a_key_that_can_t_be_a_hotkey_says_so_and_keeps_recording() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    pane.set_hotkey_name(None);
    pane.act(&PaneAction::RecordHotkey);
    let problem = (
        &RowKind::Error,
        "That can't be a hotkey: use F1–F20, or a letter or a digit with Ctrl.",
        true,
    );
    for (key, held) in [
        ("K", modifiers(false, true, true, false)),
        ("", modifiers(true, false, false, false)),
        ("F21", modifiers(true, false, false, false)),
        ("Tab", modifiers(true, false, false, false)),
    ] {
        assert_eq!(pane.record(key, held), None, "{key:?}");
        assert!(pane.recording(), "{key:?}");
        assert_eq!(hotkey_rows(&pane.rows(&text))[2], problem, "{key:?}");
    }
    pane.record("K", modifiers(true, false, false, false));
    assert_eq!(
        hotkey_rows(&pane.rows(&text)).len(),
        2,
        "a good one clears it"
    );
}

#[test]
fn a_hotkey_the_desktop_won_t_register_shows_why() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    pane.set_hotkey_name(None);
    pane.set_hotkey_problem(Some(
        "The hotkey Ctrl+Alt+N is taken by another app.".into(),
    ));
    assert_eq!(
        hotkey_rows(&pane.rows(&text))[2],
        (
            &RowKind::Error,
            "The hotkey Ctrl+Alt+N is taken by another app.",
            true
        )
    );
    pane.set_hotkey_problem(None);
    assert_eq!(hotkey_rows(&pane.rows(&text)).len(), 2);
}

/// Launch at login shows, ticked as the OS has it, only once the host says (Windows: the Run key);
/// pressing it asks the core nothing, as the host switches it.
#[test]
fn launch_at_login_shows_once_the_host_reports_it() {
    let text = HostText::new(&[]);
    let mut pane = SettingsPane::default();
    let labels = |pane: &SettingsPane| -> Vec<String> {
        general(&pane.rows(&text))
            .iter()
            .map(|r| r.1.to_owned())
            .collect()
    };
    assert!(!labels(&pane).contains(&"Launch at login".to_owned()));
    for on in [true, false] {
        pane.set_launch_at_login(on);
        let rows = pane.rows(&text);
        let general = general(&rows);
        let check = RowKind::Check {
            on,
            action: PaneAction::LaunchAtLogin,
        };
        assert_eq!(general.last(), Some(&(&check, "Launch at login", false)));
    }
    assert_eq!(pane.act(&PaneAction::LaunchAtLogin), None);
}

#[test]
fn a_row_is_the_same_control_ticked_or_not() {
    let row = |kind: RowKind, label: &str| Row {
        kind,
        label: label.into(),
        indent: false,
        accessible_label: None,
    };
    let enabled = |on, id: &str| RowKind::Check {
        on,
        action: PaneAction::Enabled(id.into()),
    };
    let weather = row(enabled(true, "a.b.weather"), "Weather");
    assert!(weather.same_control(&row(enabled(false, "a.b.weather"), "Weather")));
    assert!(
        weather.same_control(&row(enabled(true, "a.b.weather"), "Weather 2")),
        "its words may change, as Record Hotkey's do"
    );
    assert!(!weather.same_control(&row(enabled(true, "a.b.timer"), "Weather")));
    let up = row(
        RowKind::Button(PaneAction::MoveUp("a.b.weather".into())),
        "Move up",
    );
    assert!(up.same_control(&up.clone()));
    assert!(!up.same_control(&row(
        RowKind::Button(PaneAction::MoveDown("a.b.weather".into())),
        "Move up"
    )));
    assert!(!up.same_control(&weather));
    let named = Row {
        accessible_label: Some("Move Weather up".into()),
        ..up.clone()
    };
    assert!(
        up.same_control(&named),
        "whatever it says to a screen reader"
    );
}
