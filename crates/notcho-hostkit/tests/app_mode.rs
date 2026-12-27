//! Single-app mode on Windows and Linux (spec §15.8): the config `notcho build --app` puts beside
//! the executable makes the app a standalone app around one plugin.

use std::path::Path;

use notcho_hostkit::app_mode::{AppMode, CONFIG_NAME, InvalidConfig};
use notcho_hostkit::host_text::HostText;
use tempfile::tempdir;

const CONFIG: &str = r#"{
  "plugin": "Plugins/com.example.weather-1.2.0.notchoplugin",
  "app": { "name": "Weather", "bundleId": "com.example.weather", "version": "1.2.0" }
}"#;

fn single(development: bool) -> AppMode {
    AppMode::Single {
        name: "Weather".to_owned(),
        bundle_id: "com.example.weather".to_owned(),
        plugin: "Plugins/com.example.weather-1.2.0.notchoplugin".to_owned(),
        version: Some("1.2.0".to_owned()),
        development,
    }
}

fn read(json: &str) -> Result<AppMode, InvalidConfig> {
    AppMode::read(Some(json.as_bytes()))
}

#[test]
fn without_a_config_the_app_is_notcho() {
    assert_eq!(AppMode::read(None), Ok(AppMode::Shared));
}

#[test]
fn the_config_names_the_app_and_its_plugin() {
    assert_eq!(read(CONFIG), Ok(single(false)));
    let development = CONFIG.replacen('{', r#"{ "development": true,"#, 1);
    assert_eq!(read(&development), Ok(single(true)));
}

#[test]
fn a_config_that_breaks_the_rules_is_invalid() {
    let broken = [
        "not json",
        "[]",
        r#"{ "app": { "name": "Weather", "bundleId": "com.example.weather" } }"#,
        r#"{ "plugin": "Plugins/a.notchoplugin" }"#,
        r#"{ "plugin": "Plugins/a.notchoplugin", "app": { "bundleId": "com.example.a" } }"#,
        r#"{ "plugin": "Plugins/a.notchoplugin", "app": { "name": "", "bundleId": "com.example.a" } }"#,
        r#"{ "plugin": "Plugins/a.notchoplugin", "app": { "name": "A" } }"#,
        r#"{ "plugin": "Plugins/a.notchoplugin", "app": { "name": "A", "bundleId": 1 } }"#,
        r#"{ "plugin": 1, "app": { "name": "A", "bundleId": "com.example.a" } }"#,
        r#"{ "plugin": "Plugins/a.notchoplugin", "app": { "name": "A", "bundleId": "com.example.a" }, "development": "yes" }"#,
        r#"{ "plugin": "Plugins/a.notchoplugin", "app": { "name": "A", "bundleId": "com.example.a", "version": 1 } }"#,
        r#"{ "plugin": "Plugins/a.notchoplugin", "app": { "name": "A", "bundleId": "com.example.a", "version": "" } }"#,
    ];
    for json in broken {
        assert_eq!(read(json), Err(InvalidConfig), "{json}");
    }
}

#[test]
fn the_plugin_is_a_package_directly_in_plugins() {
    let with = |plugin: &str| {
        format!(
            r#"{{ "plugin": "{plugin}", "app": {{ "name": "A", "bundleId": "com.example.a" }} }}"#
        )
    };
    assert!(read(&with("Plugins/a.notchoplugin")).is_ok());
    for plugin in [
        "a.notchoplugin",
        "Plugins/.notchoplugin",
        "Plugins/a.zip",
        "Plugins/sub/a.notchoplugin",
        "Plugins/..\\\\a.notchoplugin",
        "Plugins/C:a.notchoplugin",
        "Other/a.notchoplugin",
    ] {
        assert_eq!(read(&with(plugin)), Err(InvalidConfig), "{plugin}");
    }
}

#[test]
fn the_bundle_id_is_reverse_dns_so_it_names_a_folder() {
    let with = |id: &str| {
        format!(
            r#"{{ "plugin": "Plugins/a.notchoplugin", "app": {{ "name": "A", "bundleId": "{id}" }} }}"#
        )
    };
    assert!(read(&with("com.example.my-app2")).is_ok());
    for id in [
        "",
        "com..example",
        ".com",
        "com/example",
        "com\\\\example",
        "com.ex ample",
        "..",
        "com.é",
        // One part: notcho's own id, its folders and window class, in either case.
        "notcho",
        "N\u{6f}tcho",
        "dev.notchonotcho.x",
        "Dev.NotchoNotcho.x",
        "com.apple.x",
    ] {
        assert_eq!(read(&with(id)), Err(InvalidConfig), "{id:?}");
    }
}

#[test]
fn the_config_is_read_beside_the_executable() {
    let dir = tempdir().unwrap();
    assert_eq!(
        AppMode::beside(dir.path()),
        Ok(AppMode::Shared),
        "none: notcho"
    );
    std::fs::write(dir.path().join(CONFIG_NAME), CONFIG).unwrap();
    assert_eq!(AppMode::beside(dir.path()), Ok(single(false)));
    std::fs::write(dir.path().join(CONFIG_NAME), "{").unwrap();
    assert_eq!(AppMode::beside(dir.path()), Err(InvalidConfig));
}

#[test]
fn a_config_that_cant_be_read_is_invalid() {
    let dir = tempdir().unwrap();
    std::fs::create_dir(dir.path().join(CONFIG_NAME)).unwrap();
    assert_eq!(AppMode::beside(dir.path()), Err(InvalidConfig));
    assert_eq!(
        InvalidConfig.to_string(),
        "the app's notcho-app.json isn't valid"
    );
}

#[test]
fn notcho_manages_plugins_and_bundles_focus() {
    let mode = AppMode::Shared;
    assert_eq!(mode.name(), "notcho");
    assert_eq!(mode.id(), "notcho");
    assert!(mode.manages_plugins());
    assert!(!mode.is_development_build());
    assert_eq!(
        mode.bundled_plugin(Path::new("my app")),
        Path::new("my app")
            .join("Plugins")
            .join("focus.notchoplugin")
    );
    assert!(mode.onboards(), "the onboarding comes before Focus's offer");
    assert!(
        !mode.offers_plugin_again(),
        "Focus declined isn't offered again"
    );
    assert_eq!(
        mode.handoff_package(Path::new("my app")),
        None,
        "notcho hands no plugin over"
    );
    assert_eq!(mode.settings_title(&HostText::new(&[])), "notcho Settings");
}

#[test]
fn a_standalone_app_offers_its_own_plugin_under_its_own_name() {
    let mode = single(false);
    assert_eq!(mode.name(), "Weather");
    assert_eq!(mode.id(), "com.example.weather");
    assert!(!mode.manages_plugins());
    assert!(!mode.is_development_build());
    assert!(single(true).is_development_build());
    let own = Path::new("my app")
        .join("Plugins")
        .join("com.example.weather-1.2.0.notchoplugin");
    assert_eq!(mode.bundled_plugin(Path::new("my app")), own);
    assert_eq!(mode.handoff_package(Path::new("my app")), Some(own));
    assert!(!mode.onboards(), "it offers its plugin at once");
    assert!(mode.offers_plugin_again(), "even once declined");
    assert_eq!(
        mode.settings_title(&HostText::new(&[])),
        "\u{2068}Weather\u{2069} Settings"
    );
}

/// About shows a standalone app's own `app.version`, as on macOS, and notcho's the runtime's.
#[test]
fn about_shows_the_app_s_own_version() {
    assert_eq!(single(false).version("0.4.0"), "1.2.0");
    assert_eq!(AppMode::Shared.version("0.4.0"), "0.4.0");
    let without = r#"{ "plugin": "Plugins/a.notchoplugin", "app": { "name": "A", "bundleId": "com.example.a" } }"#;
    assert_eq!(
        read(without).unwrap().version("0.4.0"),
        "0.4.0",
        "none: the runtime's"
    );
}
