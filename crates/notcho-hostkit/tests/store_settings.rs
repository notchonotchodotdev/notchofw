//! Settings → Store as the Windows and Linux hosts have it (spec §13.6, §15.6): the core's store
//! report read, its states, the search field, the categories and each listing's badges and button,
//! and the commands they ask; only notcho has it.

use notcho_hostkit::app_menu::CoreCommand;
use notcho_hostkit::app_mode::AppMode;
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::plugin_settings::{PaneAction, Row, RowKind, SettingsPane};
use notcho_hostkit::store_settings::{Store, StoreListing};
use serde_json::{Value, json};

fn isolated(text: &str) -> String {
    format!("\u{2068}{text}\u{2069}")
}

fn ready() -> Value {
    json!({
        "state": "ready", "error": null, "marketplace": "notcho marketplace",
        "query": "", "category": null, "categories": ["games", "widgets"],
        "listings": [
            {
                "id": "com.example.focus", "name": "Focus", "summary": "A pomodoro timer",
                "category": "widgets", "domain": "example.com", "rating": 4.25,
                "version": "1.2.0", "permissions": ["notch.alert", "storage"],
                "installed": "1.0.0", "action": "update"
            },
            {
                "id": "com.example.bare", "name": "com.example.bare", "summary": null,
                "category": null, "domain": null, "rating": null, "version": "0.1.0",
                "permissions": [], "installed": null, "action": "install"
            },
            {
                "id": "com.example.done", "name": "Done", "version": "2.0.0",
                "permissions": [], "installed": "2.0.0", "action": "installed"
            }
        ]
    })
}

fn store(json: &Value) -> Store {
    Store::parse(&json.to_string()).unwrap()
}

fn with_state(state: &str, error: Option<&str>) -> Store {
    store(&json!({
        "state": state, "error": error, "marketplace": null, "query": "",
        "category": null, "categories": [], "listings": []
    }))
}

fn rows(store: &Store) -> Vec<Row> {
    let mut rows = Vec::new();
    store.rows(&HostText::new(&[]), &mut rows);
    rows
}

fn row(kind: RowKind, label: &str, indent: bool) -> Row {
    Row {
        kind,
        label: label.to_owned(),
        indent,
        accessible_label: None,
    }
}

fn named(row: Row, name: &str) -> Row {
    Row {
        accessible_label: Some(name.to_owned()),
        ..row
    }
}

fn heading() -> Row {
    row(RowKind::Heading, "Store", false)
}

#[test]
fn the_core_s_store_parses() {
    let store = store(&ready());
    assert_eq!(store.state, "ready");
    assert_eq!(store.marketplace.as_deref(), Some("notcho marketplace"));
    assert_eq!(store.categories, ["games", "widgets"]);
    assert_eq!(
        store.listings[0],
        StoreListing {
            id: "com.example.focus".to_owned(),
            name: "Focus".to_owned(),
            summary: Some("A pomodoro timer".to_owned()),
            domain: Some("example.com".to_owned()),
            rating: Some(4.25),
            version: "1.2.0".to_owned(),
            permissions: vec!["notch.alert".to_owned(), "storage".to_owned()],
            action: "update".to_owned(),
        }
    );
    let bare = &store.listings[1];
    assert_eq!(
        (&bare.summary, &bare.domain, bare.rating),
        (&None, &None, None)
    );
    let done = &store.listings[2];
    assert_eq!(
        (&done.summary, &done.domain, done.rating),
        (&None, &None, None)
    );
}

#[test]
fn a_store_that_doesn_t_parse_is_none() {
    assert!(Store::parse("{").is_none());
    for (key, value) in [
        ("listings", json!(null)),
        ("state", json!(1)),
        ("error", json!(1)),
        ("marketplace", json!(1)),
        ("query", json!(null)),
        ("category", json!(1)),
        ("categories", json!([1])),
    ] {
        let mut bad = ready();
        bad[key] = value;
        assert!(Store::parse(&bad.to_string()).is_none(), "{key}");
    }
    for (key, value) in [
        ("id", json!(1)),
        ("name", json!(null)),
        ("summary", json!(1)),
        ("domain", json!(1)),
        ("rating", json!("five")),
        ("version", json!(1)),
        ("permissions", json!("storage")),
        ("action", json!(1)),
    ] {
        let mut bad = ready();
        bad["listings"][0][key] = value;
        assert!(Store::parse(&bad.to_string()).is_none(), "{key}");
    }
}

#[test]
fn a_closed_loading_or_unknown_store_says_it_is_loading() {
    for state in ["closed", "loading", "later"] {
        assert_eq!(
            rows(&with_state(state, None)),
            [heading(), row(RowKind::Text, "Loading the store…", false)]
        );
    }
}

#[test]
fn an_unavailable_store_says_why() {
    let rows = rows(&with_state("unavailable", None));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].kind, RowKind::Text);
    assert!(
        rows[1]
            .label
            .starts_with("The store isn't available in this version of notcho")
    );
}

#[test]
fn a_failed_store_says_why_and_offers_to_try_again() {
    assert_eq!(
        rows(&with_state("failed", Some("it timed out"))),
        [
            heading(),
            row(
                RowKind::Error,
                &format!("The store couldn't load: {}", isolated("it timed out")),
                false
            ),
            row(RowKind::Button(PaneAction::OpenStore), "Try Again", true),
        ]
    );
    let rows = rows(&with_state("failed", None));
    assert_eq!(
        rows[1].label,
        format!("The store couldn't load: {}", isolated(""))
    );
}

#[test]
fn a_ready_store_shows_the_search_the_categories_and_each_listing() {
    let verified = format!("Verified by {}", isolated("notcho marketplace"));
    let text = |label: &str| row(RowKind::Text, label, true);
    let install = |id: &str| RowKind::Button(PaneAction::StoreInstall(id.to_owned()));
    let category = |name: &str| RowKind::Check {
        on: false,
        action: PaneAction::StoreCategory(name.to_owned()),
    };
    assert_eq!(
        rows(&store(&ready())),
        [
            heading(),
            named(
                row(RowKind::Field(PaneAction::StoreSearch), "", false),
                "Search the store"
            ),
            row(category("games"), "games", true),
            row(category("widgets"), "widgets", true),
            row(RowKind::Text, "Focus", false),
            text("com.example.focus 1.2.0"),
            text("A pomodoro timer"),
            text(&verified),
            text(&format!("Verified domain: {}", isolated("example.com"))),
            text(&format!("Rated {} of 5", isolated("4.2"))),
            text(&format!(
                "Asks for: {}",
                isolated("Show alerts in the notch, Keep its own data")
            )),
            named(
                row(install("com.example.focus"), "Update", true),
                &format!("Update {}", isolated("Focus"))
            ),
            row(RowKind::Text, "com.example.bare", false),
            text("com.example.bare 0.1.0"),
            text(&verified),
            named(
                row(install("com.example.bare"), "Install", true),
                &format!("Install {}", isolated("com.example.bare"))
            ),
            row(RowKind::Text, "Done", false),
            text("com.example.done 2.0.0"),
            text(&verified),
            text("Installed"),
        ]
    );
}

#[test]
fn the_chosen_category_is_ticked_and_an_empty_search_says_so() {
    let mut json = ready();
    json["category"] = json!("games");
    json["query"] = json!("zzz");
    json["listings"] = json!([]);
    let rows = rows(&store(&json));
    assert_eq!(rows[1].label, "zzz");
    assert_eq!(
        rows[2].kind,
        RowKind::Check {
            on: true,
            action: PaneAction::StoreCategory("games".to_owned())
        }
    );
    assert_eq!(rows[4], row(RowKind::Text, "No plugins found", false));
    assert_eq!(rows.len(), 5);
}

#[test]
fn a_listing_without_a_marketplace_has_no_badge() {
    let mut json = ready();
    json["marketplace"] = json!(null);
    let rows = rows(&store(&json));
    assert!(!rows.iter().any(|r| r.label.starts_with("Verified by")));
}

#[test]
fn a_category_is_asked_for_and_pressed_again_shows_every_one() {
    let mut json = ready();
    json["query"] = json!("fo");
    let mut chosen = store(&json);
    assert_eq!(
        chosen.category("games"),
        CoreCommand::SearchStore {
            text: "fo".to_owned(),
            category: Some("games".to_owned())
        }
    );
    chosen.category = Some("games".to_owned());
    assert_eq!(
        chosen.category("games"),
        CoreCommand::SearchStore {
            text: "fo".to_owned(),
            category: None
        }
    );
}

#[test]
fn typing_asks_for_the_search_once_per_change() {
    let mut json = ready();
    json["category"] = json!("widgets");
    let mut store = store(&json);
    assert_eq!(store.typed(""), None, "what it shows already");
    assert_eq!(
        store.typed("fo"),
        Some(CoreCommand::SearchStore {
            text: "fo".to_owned(),
            category: Some("widgets".to_owned())
        })
    );
    assert_eq!(store.query, "fo");
    assert_eq!(store.typed("fo"), None);
}

#[test]
fn notcho_s_settings_show_the_store_after_the_plugins() {
    let mut pane = SettingsPane::default();
    let text = HostText::new(&[]);
    let before = pane.rows(&text);
    assert!(
        !before.iter().any(|r| r.label == "Store"),
        "until the core reports it"
    );
    pane.set_store(store(&ready()));
    let rows = pane.rows(&text);
    let at = rows.iter().position(|r| *r == heading()).unwrap();
    assert_eq!(rows[at - 1].label, "Loading plugins…");
    assert_eq!(rows[at + 1].kind, RowKind::Field(PaneAction::StoreSearch));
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

#[test]
fn a_standalone_app_has_no_store() {
    let mut pane = SettingsPane::default();
    pane.set_store(store(&ready()));
    let rows = pane.rows_in(&HostText::new(&[]), &weather());
    assert!(!rows.contains(&heading()));
    assert_eq!(pane.opening(&weather()), None);
}

#[test]
fn opening_notcho_s_settings_opens_the_store() {
    let pane = SettingsPane::default();
    assert_eq!(pane.opening(&AppMode::Shared), Some(CoreCommand::OpenStore));
}

#[test]
fn the_store_s_controls_ask_the_core() {
    let mut pane = SettingsPane::default();
    assert_eq!(
        pane.act(&PaneAction::StoreCategory("games".to_owned())),
        None
    );
    assert_eq!(pane.typed("fo"), None, "no store yet");
    pane.set_store(store(&ready()));
    assert_eq!(
        pane.act(&PaneAction::OpenStore),
        Some(CoreCommand::OpenStore)
    );
    assert_eq!(pane.act(&PaneAction::StoreSearch), None);
    assert_eq!(
        pane.act(&PaneAction::StoreCategory("games".to_owned())),
        Some(CoreCommand::SearchStore {
            text: String::new(),
            category: Some("games".to_owned())
        })
    );
    assert_eq!(
        pane.act(&PaneAction::StoreInstall("com.example.bare".to_owned())),
        Some(CoreCommand::InstallFromStore("com.example.bare".to_owned()))
    );
    assert_eq!(
        pane.typed("fo"),
        Some(CoreCommand::SearchStore {
            text: "fo".to_owned(),
            category: None
        })
    );
}

#[test]
fn the_search_field_is_the_same_control_whatever_it_shows() {
    let field = |label: &str| row(RowKind::Field(PaneAction::StoreSearch), label, false);
    assert!(field("a").same_control(&field("ab")));
}
