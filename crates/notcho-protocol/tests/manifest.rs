//! Plugin manifest, schema v1 (spec §12.2): one test per rule.

use notcho_protocol::manifest::{
    AppCategory, AppInfo, AppUpdates, Build, Category, Manifest, ManifestError, Permission,
    Presentation, excluded_by_engines,
};
use serde_json::{Value, json};

fn base() -> Value {
    json!({
        "schemaVersion": 1,
        "id": "com.example.focus",
        "name": "Focus",
        "version": "1.0.0",
        "category": "widget",
        "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" },
    })
}

fn with(field: &str, value: Value) -> Value {
    let mut m = base();
    m[field] = value;
    m
}

fn parse(m: &Value) -> Result<(Manifest, Vec<String>), ManifestError> {
    Manifest::parse(&m.to_string())
}

fn ok(m: &Value) -> Manifest {
    parse(m)
        .unwrap_or_else(|e| panic!("{m} should pass: {e}"))
        .0
}

fn rejects(m: &Value, field: &str) -> String {
    match parse(m) {
        Ok(_) => panic!("{m} should be rejected"),
        Err(e) => {
            assert_eq!(e.field, field, "{e}");
            e.to_string()
        }
    }
}

#[test]
fn the_spec_example_is_valid() {
    let (m, warnings) = parse(&json!({
        "$schema": "https://notchonotcho.dev/schema/manifest-v1.json",
        "schemaVersion": 1,
        "id": "com.example.focus",
        "name": "Focus",
        "version": "1.0.0",
        "description": "A Pomodoro timer in your notch",
        "author": "Example",
        "category": "alert",
        "presentation": "on-demand",
        "engines": { "notcho": "^1.0.0" },
        "permissions": ["notch.alert", "storage"],
        "network": { "hosts": [] }
    }))
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(m.id(), "com.example.focus");
    assert_eq!(m.name(), "Focus");
    assert_eq!(m.version().to_string(), "1.0.0");
    assert_eq!(m.description(), Some("A Pomodoro timer in your notch"));
    assert_eq!(m.author(), Some("Example"));
    assert_eq!(m.category(), Category::Alert);
    assert_eq!(m.presentation(), Presentation::OnDemand);
    assert_eq!(
        m.permissions(),
        [Permission::NotchAlert, Permission::Storage]
    );
    assert!(m.network_hosts().is_empty());
    assert_eq!(m.build(), None);
}

#[test]
fn optional_fields_have_defaults() {
    let m = ok(&base());
    assert_eq!((m.description(), m.author()), (None, None));
    assert!(m.permissions().is_empty());
}

// ---- Schema version and shape -------------------------------------------------------------------

#[test]
fn schema_version_2_is_rejected_with_a_clear_message() {
    let e = rejects(&with("schemaVersion", json!(2)), "schemaVersion");
    assert!(e.contains("schemaVersion 2 is not supported"), "{e}");
    assert!(e.contains("schema version 1"), "{e}");
}

#[test]
fn schema_version_is_required_and_must_be_a_number() {
    let mut m = base();
    m.as_object_mut().unwrap().remove("schemaVersion");
    assert!(rejects(&m, "schemaVersion").contains("required"));
    rejects(&with("schemaVersion", json!("1")), "schemaVersion");
}

#[test]
fn text_that_is_not_a_json_object_is_rejected() {
    for bad in ["", "[]", "{", "1"] {
        let e = Manifest::parse(bad).unwrap_err();
        assert_eq!(e.field, "notcho.json", "{bad}");
    }
}

#[test]
fn a_missing_or_mistyped_field_names_it() {
    let mut m = base();
    m.as_object_mut().unwrap().remove("name");
    assert!(rejects(&m, "notcho.json").contains("name"));
    rejects(&with("engines", json!({ "notcho": 1 })), "engines.notcho");
}

#[test]
fn an_unknown_top_level_field_is_a_warning() {
    let (_, warnings) = parse(&with("homepage", json!("https://example.com"))).unwrap();
    assert_eq!(warnings, ["unknown field `homepage` ignored"]);
}

#[test]
fn an_unknown_field_in_a_section_is_named_by_its_path() {
    let mut m = base();
    // A `?` key is the author's, not serde_ignored's marker for an optional section.
    m["network"] = json!({ "proxy": true, "?": 1 });
    m["build"] = json!({ "sdk": "1.0.0", "abi": 1, "bundler": "esbuild" });
    m["engines"]["node"] = json!(">=20");
    let (_, warnings) = parse(&m).unwrap();
    assert_eq!(
        warnings,
        [
            "unknown field `build.bundler` ignored",
            "unknown field `engines.node` ignored",
            "unknown field `network.?` ignored",
            "unknown field `network.proxy` ignored",
        ]
    );
}

// ---- id -----------------------------------------------------------------------------------------

#[test]
fn id_rules() {
    ok(&with("id", json!("com.example.my-plugin2")));
    // Only the first segment names the folder's device: `com.con.focus` and `cons.example.app` are fine.
    ok(&with("id", json!("com.con.focus")));
    ok(&with("id", json!("cons.example.app")));
    ok(&with("id", json!("com10.example.app")));
    ok(&with(
        "id",
        json!(format!("com.example.{}", "a".repeat(128 - 12))),
    ));
    let cases = [
        ("com.Example.focus", "lowercase"),
        ("example.focus", "3 segments"),
        (&format!("com.example.{}", "a".repeat(128 - 11)), "128"),
        ("dev.notchonotcho.focus", "reserved"),
        ("com.apple.focus", "reserved"),
        ("com.example.focus.", "empty segment"),
        ("com..example.focus", "empty segment"),
        ("com.exämple.focus", "lowercase"),
        ("com.example.my_plugin", "lowercase"),
        ("con.example.focus", "Windows device name"),
        ("nul.example.focus", "Windows device name"),
        ("lpt9.example.focus", "Windows device name"),
        ("com1.example.focus", "Windows device name"),
    ];
    for (id, message) in cases {
        let e = rejects(&with("id", json!(id)), "id");
        assert!(e.contains(message), "{id}: {e}");
    }
}

/// The id names the plugin's folder (spec §13.5), so no id can reach outside it.
#[test]
fn an_id_that_could_name_a_path_outside_its_folder_is_rejected() {
    for id in [
        "../com.example.focus",
        "com.example/../../x",
        "com.example.focus/..",
        "/com.example.focus",
        "com\\example\\focus",
        "com.example.foc:us",
        "com.example.foc\0us",
        ".com.example.focus",
        "~/com.example.focus",
        "com.example.%2e%2e",
    ] {
        rejects(&with("id", json!(id)), "id");
    }
}

// ---- name ---------------------------------------------------------------------------------------

#[test]
fn name_is_1_to_40_characters() {
    ok(&with("name", json!("a")));
    ok(&with("name", json!("é".repeat(40))));
    for name in [String::new(), "   ".into(), "a".repeat(41)] {
        let e = rejects(&with("name", json!(name)), "name");
        assert!(e.contains("1 to 40"), "{e}");
    }
}

// ---- locales (T-1223) --------------------------------------------------------------------------

#[test]
fn the_default_locale_is_a_language_tag() {
    assert_eq!(ok(&base()).default_locale(), None);
    assert_eq!(
        ok(&with("defaultLocale", json!("pt-BR"))).default_locale(),
        Some("pt-BR")
    );
    for tag in ["", "english", "e", "en_US", "en-", "-en", "12"] {
        let e = rejects(&with("defaultLocale", json!(tag)), "defaultLocale");
        assert!(e.contains("BCP 47"), "{e}");
    }
}

#[test]
fn the_name_and_description_are_localized_by_the_users_first_language_that_has_them() {
    let mut m = with("description", json!("A timer"));
    m["localized"] = json!({
        "fr": { "name": "Concentration", "description": "Un minuteur" },
        "de-AT": { "name": "Fokus" },
    });
    let m = ok(&m);
    let langs = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        m.name_in(&langs(&["fr-CA", "en"])),
        "Concentration",
        "by its language"
    );
    assert_eq!(m.description_in(&langs(&["FR"])), Some("Un minuteur"));
    assert_eq!(m.name_in(&langs(&["de-AT"])), "Fokus");
    assert_eq!(
        m.description_in(&langs(&["de-AT", "fr"])),
        Some("Un minuteur"),
        "the next that has it"
    );
    assert_eq!(m.name_in(&langs(&["ja", "de"])), "Fokus");
    assert_eq!(m.name_in(&langs(&["ja"])), "Focus", "the manifest's own");
    assert_eq!(m.description_in(&[]), Some("A timer"));
}

#[test]
fn a_localized_name_follows_the_name_rule_and_languages_are_tags() {
    let localized = |value: Value| {
        let mut m = base();
        m["localized"] = value;
        m
    };
    let e = rejects(
        &localized(json!({ "fr": { "name": "a".repeat(41) } })),
        "localized.fr.name",
    );
    assert!(e.contains("1 to 40"), "{e}");
    let e = rejects(&localized(json!({ "not a tag": {} })), "localized");
    assert!(e.contains("BCP 47"), "{e}");
    ok(&localized(json!({ "fr": {} })));
}

// ---- version ------------------------------------------------------------------------------------

#[test]
fn version_is_semver_with_pre_releases_and_build_metadata() {
    assert_eq!(
        ok(&with("version", json!("1.2.3-beta.1")))
            .version()
            .to_string(),
        "1.2.3-beta.1"
    );
    assert_eq!(
        ok(&with("version", json!("1.2.3+build.7")))
            .version()
            .to_string(),
        "1.2.3+build.7"
    );
    for bad in ["1.0", "v1.0.0", " 1.0.0", "01.0.0", "one"] {
        let e = rejects(&with("version", json!(bad)), "version");
        assert!(e.contains("semver"), "{bad}: {e}");
    }
}

// ---- category and presentation ------------------------------------------------------------------

#[test]
fn every_category_and_presentation_parses() {
    for (name, category) in [
        ("media", Category::Media),
        ("progress", Category::Progress),
        ("widget", Category::Widget),
        ("ambient", Category::Ambient),
    ] {
        assert_eq!(ok(&with("category", json!(name))).category(), category);
    }
    assert_eq!(
        ok(&with("presentation", json!("persistent"))).presentation(),
        Presentation::Persistent
    );
    rejects(&with("category", json!("game")), "category");
    rejects(&with("presentation", json!("always")), "presentation");
}

#[test]
fn category_alert_requires_the_notch_alert_permission() {
    let e = rejects(&with("category", json!("alert")), "category");
    assert!(e.contains("notch.alert"), "{e}");
}

// ---- app (standalone builds, M23) -------------------------------------------------------------

fn app(section: Value) -> Value {
    with("app", section)
}

#[test]
fn without_an_app_section_the_app_comes_from_the_plugin_fields() {
    let mut m = with("version", json!("1.2.3-beta.1+build.7"));
    m["author"] = json!("Example");
    assert_eq!(
        ok(&m).app(),
        AppInfo {
            name: "Focus".into(),
            bundle_id: "com.example.focus".into(),
            icon: None,
            version: "1.2.3".into(),
            copyright: Some("Copyright © Example".into()),
            category: AppCategory::Utilities,
            minimum_system_version: "14.0".into(),
            updates: None,
        }
    );
    assert_eq!(ok(&base()).app().copyright, None, "no author, no copyright");
    assert_eq!(ok(&app(json!(null))).app(), ok(&base()).app());
    assert_eq!(ok(&app(json!({}))).app(), ok(&base()).app());
}

#[test]
fn the_app_section_overrides_each_default() {
    let section = json!({
        "name": "Focus Timer",
        "bundleId": "com.Example.FocusTimer",
        "icon": "assets/app/Icon.PNG",
        "version": "2.0.10",
        "copyright": "© 2026 Example Ltd",
        "category": "productivity",
        "minimumSystemVersion": "15.2",
        "updates": { "feedUrl": FEED, "publicKey": KEY },
    });
    assert_eq!(
        ok(&app(section)).app(),
        AppInfo {
            name: "Focus Timer".into(),
            bundle_id: "com.Example.FocusTimer".into(),
            icon: Some("assets/app/Icon.PNG".into()),
            version: "2.0.10".into(),
            copyright: Some("© 2026 Example Ltd".into()),
            category: AppCategory::Productivity,
            minimum_system_version: "15.2".into(),
            updates: Some(AppUpdates {
                feed_url: FEED.into(),
                public_key: KEY.into(),
            }),
        }
    );
}

const FEED: &str = "https://example.com/focus/appcast.xml";
/// An EdDSA public key as Sparkle's `generate_keys` prints it: 32 bytes in base64.
const KEY: &str = "J9Hb4hMebM/q1U9sSv22uRo2sfvDzOIi+QXQH9+th2U=";

fn updates(section: Value) -> Value {
    app(json!({ "updates": section }))
}

#[test]
fn updates_need_an_https_feed() {
    for good in [
        FEED,
        "https://example.com",
        "https://cdn.example.com:8443/a/b.xml?x=1",
    ] {
        let m = ok(&updates(json!({ "feedUrl": good, "publicKey": KEY })));
        assert_eq!(m.app().updates.map(|u| u.feed_url), Some(good.into()));
    }
    for bad in [
        "http://example.com/appcast.xml",
        "https://",
        "https:///appcast.xml",
        "https://example.com/app cast.xml",
        "https://example.com/\u{7}",
        "example.com/appcast.xml",
        "",
    ] {
        let e = rejects(
            &updates(json!({ "feedUrl": bad, "publicKey": KEY })),
            "app.updates.feedUrl",
        );
        assert!(e.contains("is not an https URL"), "{bad}: {e}");
    }
}

#[test]
fn updates_need_an_eddsa_public_key() {
    for bad in [
        "",
        "J9Hb4hMebM/q1U9sSv22uRo2sfvDzOIi+QXQH9+th2U",
        "J9Hb4hMebM/q1U9sSv22uRo2sfvDzOIi+QXQH9+th2V=",
        "J9Hb4hMebM/q1U9sSv22uRo2sfvDzOIi+QXQH9+th2U=A",
        "J9Hb4hMebM_q1U9sSv22uRo2sfvDzOIi-QXQH9+th2U=",
        "AAAA",
    ] {
        let e = rejects(
            &updates(json!({ "feedUrl": FEED, "publicKey": bad })),
            "app.updates.publicKey",
        );
        assert!(e.contains("is not an EdDSA public key"), "{bad}: {e}");
    }
}

#[test]
fn updates_need_both_fields() {
    rejects(&updates(json!("https://example.com")), "app.updates");
    let e = rejects(&updates(json!({ "publicKey": KEY })), "app.updates");
    assert!(e.contains("feedUrl"), "{e}");
    let e = rejects(&updates(json!({ "feedUrl": FEED })), "app.updates");
    assert!(e.contains("publicKey"), "{e}");
    assert_eq!(ok(&updates(json!(null))).app().updates, None);
}

#[test]
fn every_app_category_parses_and_an_unknown_one_may_need_a_newer_notcho() {
    for (name, category) in [
        ("business", AppCategory::Business),
        ("developer-tools", AppCategory::DeveloperTools),
        ("education", AppCategory::Education),
        ("entertainment", AppCategory::Entertainment),
        ("finance", AppCategory::Finance),
        ("games", AppCategory::Games),
        ("graphics-design", AppCategory::GraphicsDesign),
        ("healthcare-fitness", AppCategory::HealthcareFitness),
        ("lifestyle", AppCategory::Lifestyle),
        ("medical", AppCategory::Medical),
        ("music", AppCategory::Music),
        ("news", AppCategory::News),
        ("photography", AppCategory::Photography),
        ("productivity", AppCategory::Productivity),
        ("reference", AppCategory::Reference),
        ("social-networking", AppCategory::SocialNetworking),
        ("sports", AppCategory::Sports),
        ("travel", AppCategory::Travel),
        ("utilities", AppCategory::Utilities),
        ("video", AppCategory::Video),
        ("weather", AppCategory::Weather),
    ] {
        let parsed = ok(&app(json!({ "category": name }))).app().category;
        assert_eq!(parsed, category);
        assert_eq!(
            parsed.uti(),
            format!("public.app-category.{name}"),
            "the Info.plist value"
        );
    }
    let e = rejects(&app(json!({ "category": "notches" })), "app.category");
    assert!(e.contains("may need a newer notcho"), "{e}");
}

#[test]
fn the_app_name_is_1_to_40_characters() {
    ok(&app(json!({ "name": "x".repeat(40) })));
    for bad in [String::new(), "  ".into(), "x".repeat(41)] {
        let e = rejects(&app(json!({ "name": bad })), "app.name");
        assert!(e.contains("1 to 40"), "{e}");
    }
}

#[test]
fn the_bundle_id_is_reverse_dns_of_letters_digits_and_dashes() {
    for good in [
        "com.example",
        "com.Example.My-App2",
        &format!("com.{}", "a".repeat(151)),
    ] {
        assert_eq!(ok(&app(json!({ "bundleId": good }))).app().bundle_id, good);
    }
    for (bad, why) in [
        ("com.example.my_app", "letters, digits"),
        ("com.example.café", "letters, digits"),
        ("com.example.my app", "letters, digits"),
        (&format!("com.{}", "a".repeat(152)), "155"),
        ("com..example", "empty segment"),
        (".com.example", "empty segment"),
        ("com.example.", "empty segment"),
        ("example", "2 segments"),
        ("dev.notchonotcho.app", "reserved"),
        ("Com.Apple.Mine", "reserved"),
    ] {
        let e = rejects(&app(json!({ "bundleId": bad })), "app.bundleId");
        assert!(e.contains(why), "{bad}: {e}");
    }
}

#[test]
fn the_icon_is_a_png_under_assets() {
    for good in ["assets/icon.png", "assets/app/icon@2x.PNG"] {
        assert_eq!(
            ok(&app(json!({ "icon": good }))).app().icon.as_deref(),
            Some(good)
        );
    }
    for bad in [
        "icon.png",
        "/assets/icon.png",
        "assets/icon.jpg",
        "assets/icon",
        "assets/",
        "assets/.png",
        "assets//icon.png",
        "assets/./icon.png",
        "assets/../icon.png",
        "assets\\icon.png",
        "assets/app\\icon.png",
        "assets/€€",
        "assets/c:icon.png",
        "assets/icon\u{0}.png",
    ] {
        let e = rejects(&app(json!({ "icon": bad })), "app.icon");
        assert!(e.contains("PNG under assets/"), "{bad}: {e}");
    }
}

#[test]
fn the_app_version_is_three_whole_numbers() {
    for good in ["1.0.0", "0.0.1", "10.20.30"] {
        assert_eq!(ok(&app(json!({ "version": good }))).app().version, good);
    }
    for bad in [
        "1.0",
        "1.0.0.0",
        "1.0.0-beta.1",
        "1.0.0+7",
        "01.0.0",
        "v1.0.0",
        "1.x.0",
        "",
    ] {
        let e = rejects(&app(json!({ "version": bad })), "app.version");
        assert!(e.contains("three whole numbers"), "{bad}: {e}");
    }
}

#[test]
fn the_minimum_system_version_is_macos_14_or_later() {
    for good in ["14", "14.0", "14.6.1", "26.0"] {
        assert_eq!(
            ok(&app(json!({ "minimumSystemVersion": good })))
                .app()
                .minimum_system_version,
            good
        );
    }
    for (bad, why) in [
        ("13.6", "macOS 14"),
        ("10.15", "macOS 14"),
        ("14.0.0.1", "such as 14.0"),
        ("14.x", "such as 14.0"),
        ("014.0", "such as 14.0"),
        ("", "such as 14.0"),
    ] {
        let e = rejects(
            &app(json!({ "minimumSystemVersion": bad })),
            "app.minimumSystemVersion",
        );
        assert!(e.contains(why), "{bad}: {e}");
    }
}

#[test]
fn the_app_section_warns_about_unknown_fields_and_names_mistyped_ones() {
    let (_, warnings) = parse(&app(json!({ "homepage": "https://example.com" }))).unwrap();
    assert_eq!(warnings, ["unknown field `app.homepage` ignored"]);
    let (_, warnings) = parse(&updates(
        json!({ "feedUrl": FEED, "publicKey": KEY, "channel": "beta" }),
    ))
    .unwrap();
    assert_eq!(warnings, ["unknown field `app.updates.channel` ignored"]);
    rejects(&app(json!("Focus")), "app");
    rejects(&app(json!({ "name": 1 })), "app.name");
    rejects(&app(json!({ "copyright": false })), "app.copyright");
}

// ---- engines ------------------------------------------------------------------------------------

#[test]
fn engines_is_a_semver_range_the_host_is_checked_against() {
    let m = ok(&base());
    assert!(m.supports_host("1.0.0"));
    assert!(m.supports_host("1.9.2"));
    assert!(!m.supports_host("2.0.0"));
    assert!(!m.supports_host("0.9.0"));
    assert!(
        !m.supports_host("1.1.0-beta.1"),
        "a pre-release host doesn't match ^1.0.0"
    );
    assert!(!m.supports_host("not a version"));
    let pre = ok(&with("engines", json!({ "notcho": "^1.1.0-beta.1" })));
    assert!(
        pre.supports_host("1.1.0-beta.2"),
        "a range that includes pre-releases"
    );
    assert_eq!(m.engines(), "^1.0.0", "as written, to name it in an error");
    let e = rejects(
        &with("engines", json!({ "notcho": "not a range" })),
        "engines.notcho",
    );
    assert!(e.contains("range"), "{e}");
}

#[test]
fn engines_follows_npm_range_syntax() {
    let engines = |range: &str| with("engines", json!({ "notcho": range }));
    for range in [
        "",
        "   ",
        "||",
        "x",
        "1.X",
        "*",
        " ^1.0.0 ",
        "\t ^1.0.0 \n",
        ">=1.0.0 <2.0.0",
        ">=1 <2 || 3",
        "1.0.0 - 2.0.0",
        "1.0.0  -  2.0.0",
        "~>1.0",
        "~ 1.0",
        ">= 1.0.0",
        "v1.0.0",
        "=1.0.0",
        "0.1.0",
        "^1.0.0-beta.1+build.5",
        "1.0.0-beta-2.0",
        "1.0.0-beta-01",
        "1.0.0-0a.0+01",
        "=v1",
        "<=v1",
        ">=x",
        "1.0.0 - v2",
        "1 - 2.x",
        "x.x.x-beta",
        "  ||  ^1  ",
    ] {
        ok(&engines(range));
    }
    for range in [
        "^1.0.0 garbage",
        "01.0.0",
        "1.00.0",
        "1.0.0 - ",
        "- 1.0.0",
        "1.0.0 - 2.0.0 - 3.0.0",
        ">1.0.0 <=",
        ">1.0.0 || <",
        "1.0.0-beta 01",
        "1.2.3.4",
        "1.x.x.x",
        "1.0-beta",
        "1..0",
        "1.0.0-01",
        "1.0.0-",
        "1.0.0+",
        "1.0.0-a..b",
        "1.0.0+b_1",
        "1.0.0-b_1",
        "1.0.0-ü",
        "1.0.0+ü",
        "1.0.0 - 02.0.0",
        "01.0.0 - 2.0.0",
        "v=1.0.0",
        "v 1.0.0",
        "~^1",
        "<>1",
        "1.0.0- 2.0.0",
        "a",
    ] {
        let e = rejects(&engines(range), "engines.notcho");
        assert!(e.contains("is not a semver range"), "{range}: {e}");
    }
}

// ---- permissions --------------------------------------------------------------------------------

#[test]
fn every_permission_parses() {
    let all = [
        "notch.alert",
        "storage",
        "network",
        "clipboard.read",
        "clipboard.write",
        "openUrl",
    ];
    let mut m = with("permissions", json!(all));
    m["category"] = json!("alert");
    m["network"] = json!({ "hosts": ["api.example.com"] });
    let names: Vec<_> = ok(&m).permissions().iter().map(|p| p.as_str()).collect();
    assert_eq!(names, all);
}

#[test]
fn a_duplicate_or_unknown_permission_is_rejected() {
    let e = rejects(
        &with("permissions", json!(["storage", "storage"])),
        "permissions",
    );
    assert!(e.contains("`storage` is listed twice"), "{e}");
    rejects(&with("permissions", json!(["camera"])), "permissions[0]");
}

#[test]
fn a_value_this_version_lacks_may_need_a_newer_notcho_naming_its_range_when_readable() {
    let hint = "it may need a newer notcho";
    let e = rejects(&with("category", json!("game")), "category");
    assert!(
        e.ends_with(&format!("{hint} (engines.notcho is `^1.0.0`)")),
        "{e}"
    );
    // Read before the missing `engines` is: the value's message just lacks the range.
    let mut m = with("permissions", json!(["camera"]));
    m.as_object_mut().unwrap().remove("engines");
    let e = rejects(&m, "permissions[0]");
    assert!(e.ends_with(hint), "{e}");
    // Read before `engines` (fields are read in name order), so its wrong type isn't reached.
    let mut m = with("category", json!("game"));
    m["engines"] = json!({ "notcho": 1 });
    assert!(rejects(&m, "category").ends_with(hint));
    // A value of the wrong type is not a newer one.
    let e = rejects(&with("category", json!(1)), "category");
    assert!(!e.contains(hint), "{e}");
}

#[test]
fn a_readable_engines_range_that_excludes_the_host_is_read_however_the_rest_reads() {
    let excluded = |m: &Value, host: &str| excluded_by_engines(&m.to_string(), host);
    let mut newer = with("category", json!("game"));
    newer["engines"] = json!({ "notcho": "^1.4.0" });
    let named = Some((String::from("com.example.focus"), String::from("^1.4.0")));
    assert_eq!(
        excluded(&newer, "1.0.0"),
        named,
        "a value this version lacks"
    );
    assert_eq!(
        excluded(&newer, "not a version"),
        named,
        "as supports_host reads it"
    );
    assert_eq!(
        excluded(&newer, "1.4.2"),
        None,
        "the range includes the host"
    );
    for range in [json!("banana"), json!("^1.4.0 or later"), json!(1)] {
        newer["engines"] = json!({ "notcho": range });
        assert_eq!(excluded(&newer, "1.0.0"), None, "unreadable {range}");
    }
    newer["engines"] = json!({ "notcho": "^1.4.0" });
    for id in [json!("Bad"), json!(1)] {
        newer["id"] = id;
        assert_eq!(excluded(&newer, "1.0.0"), None, "no plugin to name");
    }
    newer.as_object_mut().unwrap().remove("id");
    assert_eq!(excluded(&newer, "1.0.0"), None);
    assert_eq!(excluded_by_engines("not json", "1.0.0"), None);
    assert_eq!(excluded_by_engines("[]", "1.0.0"), None);
}

// ---- network.hosts ------------------------------------------------------------------------------

fn network(hosts: Value) -> Value {
    let mut m = with("permissions", json!(["network"]));
    m["network"] = json!({ "hosts": hosts });
    m
}

#[test]
fn network_hosts_are_required_when_network_is_requested() {
    let e = rejects(&with("permissions", json!(["network"])), "network.hosts");
    assert!(e.contains("required"), "{e}");
    let e = rejects(&network(json!([])), "network.hosts");
    assert!(e.contains("at least one"), "{e}");
}

#[test]
fn good_hosts_pass() {
    let longest = format!("{}.com", "a".repeat(63));
    let hosts = [
        "api.example.com",
        "*.example.com",
        "xn--bcher-kva.example",
        "a-b.co",
        &longest,
    ];
    assert_eq!(ok(&network(json!(hosts))).network_hosts(), hosts);
}

#[test]
fn bad_hosts_are_rejected_with_the_reason() {
    let cases = [
        ("127.0.0.1", "IP"),
        ("[::1]", "IP"),
        ("example.com:443", "port"),
        ("https://example.com", "scheme"),
        ("example.com/api", "path"),
        ("Example.com", "lowercase"),
        ("*.", "after `*.`"),
        ("*", "after `*.`"),
        ("**.x.com", "`*.`"),
        ("api.*.com", "`*.`"),
        ("bücher.example", "punycode"),
        ("example", "two labels"),
        ("-x.example.com", "label"),
        ("x-.example.com", "label"),
        ("my_api.example.com", "label"),
        ("x..example.com", "label"),
        (&format!("{}.com", "a".repeat(64)), "label"),
        ("", "empty"),
    ];
    for (host, reason) in cases {
        let e = rejects(&network(json!([host])), "network.hosts");
        assert!(e.contains(reason), "{host}: {e}");
    }
}

#[test]
fn hosts_without_the_network_permission_are_a_warning() {
    let mut m = base();
    m["network"] = json!({ "hosts": ["api.example.com"] });
    let (_, warnings) = parse(&m).unwrap();
    assert_eq!(
        warnings,
        ["network.hosts is ignored without the `network` permission"]
    );
}

// ---- build --------------------------------------------------------------------------------------

#[test]
fn the_build_section_written_by_the_author_is_overwritten() {
    let written = ok(&with("build", json!({ "sdk": "0.0.1", "abi": 99 })));
    assert_eq!(
        written.build(),
        Some(&Build {
            sdk: "0.0.1".into(),
            abi: 99
        })
    );
    let built = written.with_build(Build {
        sdk: "1.0.0".into(),
        abi: 1,
    });
    assert_eq!(
        built.build(),
        Some(&Build {
            sdk: "1.0.0".into(),
            abi: 1
        })
    );
}

#[test]
fn an_update_keeps_the_page_unless_the_manifest_says_not_to() {
    assert!(ok(&base()).keeps_page_on_update(), "by default");
    let keeps = |value: Value| ok(&with("keepPageOnUpdate", value)).keeps_page_on_update();
    assert!(keeps(json!(null)));
    assert!(keeps(json!(true)));
    assert!(!keeps(json!(false)));
    rejects(&with("keepPageOnUpdate", json!("no")), "keepPageOnUpdate");
}

#[test]
fn a_range_includes_a_host_as_engines_does() {
    use notcho_protocol::manifest::{engines_include, is_semver_range};
    assert!(is_semver_range("^1.0.0"));
    assert!(!is_semver_range("^1.0.0 or so"));
    assert!(engines_include("^1.0.0", "1.4.0"));
    assert!(!engines_include("^2.0.0", "1.4.0"));
    assert!(!engines_include("^1.0.0 or so", "1.4.0"), "not npm syntax");
    assert!(!engines_include("^1.0.0", "one"), "not a version");
}

#[test]
fn an_update_feed_is_an_https_url_or_none() {
    assert_eq!(ok(&base()).updates(), None, "by default");
    let feed = "https://example.com/focus/feed.json";
    assert_eq!(ok(&with("updates", json!(feed))).updates(), Some(feed));
    assert_eq!(ok(&with("updates", json!(null))).updates(), None);
    rejects(
        &with("updates", json!("http://example.com/feed.json")),
        "updates",
    );
}

#[test]
fn a_paid_plugin_names_the_marketplace_whose_license_it_needs() {
    assert_eq!(ok(&base()).license(), None, "free by default");
    let paid = json!({ "marketplace": "market.notchonotcho.dev" });
    assert_eq!(
        ok(&with("license", paid)).license(),
        Some("market.notchonotcho.dev")
    );
    assert_eq!(ok(&with("license", json!(null))).license(), None);
    rejects(
        &with("license", json!({ "marketplace": " " })),
        "license.marketplace",
    );
    rejects(&with("license", json!("market")), "license");
}

#[test]
fn a_range_that_allows_a_notcho_older_than_1_0_0_is_told() {
    let engines = |range: &str| {
        let manifest = ok(&with("engines", json!({ "notcho": range })));
        manifest.allows_hosts_before_licenses()
    };
    for older in [
        "*",
        ">=0.9.0",
        "^0.9.0",
        "^0.9.0 || ^1.0.0",
        "<2.0.0",
        "1.0.0-beta - 1.2.0 || 0.1.0",
    ] {
        assert!(engines(older), "{older}");
    }
    for newer in [
        "^1.0.0",
        ">=1.0.0",
        "1.2.3",
        "^1.0.0-beta",
        ">=1.0.0-0",
        "^2.0.0",
    ] {
        assert!(!engines(newer), "{newer}");
    }
}
