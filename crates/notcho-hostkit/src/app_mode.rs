//! How the app runs (spec §15.8): notcho, which hosts the plugins the user installs, or a
//! standalone app `notcho build --app` made around one plugin, which the config it puts beside
//! the executable (`notcho-app.json`) names with the app's name and id. `NotchoHostKit`'s
//! `AppMode`, as the Windows and Linux hosts have it.

use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use notcho_protocol::manifest::bundle_id_problem;
use serde_json::Value;

use crate::host_text::{HostText, Message};

/// The single-app config's file name, beside the executable.
pub const CONFIG_NAME: &str = "notcho-app.json";
/// What notcho calls itself, and the folders, window class and desktop id it uses.
const NOTCHO: &str = "notcho"; // not localized: the brand
const PLUGINS: &str = "Plugins/"; // not localized: a folder name
const PACKAGE: &str = ".notchoplugin"; // not localized: a file extension
/// The package notcho bundles, Focus, in `Plugins/` beside its executable.
const FOCUS: &str = "focus.notchoplugin"; // not localized: a file name

/// The app's config is there but isn't one: the app can't start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidConfig;

impl fmt::Display for InvalidConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // not localized: stderr, as the app quits
        write!(f, "the app's {CONFIG_NAME} isn't valid")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppMode {
    Shared,
    /// `name`, `bundle_id` and `version` (About's) are the app's, `plugin` its package's path beside
    /// the executable (`Plugins/<file>.notchoplugin`), and a development build takes no part in the handoff.
    Single {
        name: String,
        bundle_id: String,
        plugin: String,
        version: Option<String>,
        development: bool,
    },
}

impl AppMode {
    /// The mode `config` says (`None` without one: notcho). `{ "plugin": "Plugins/<file>.notchoplugin",
    /// "app": { "name", "bundleId", "version", … } }`, as `notcho build --app` writes it; `app.version`
    /// and `development` are optional.
    pub fn read(config: Option<&[u8]>) -> Result<Self, InvalidConfig> {
        let Some(config) = config else {
            return Ok(Self::Shared);
        };
        let config: Value = serde_json::from_slice(config).map_err(|_| InvalidConfig)?;
        let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
        let plugin = text(config.get("plugin")).filter(|p| is_package_path(p));
        let name = text(config.pointer("/app/name")).filter(|n| !n.is_empty());
        let bundle_id = text(config.pointer("/app/bundleId")).filter(|id| is_bundle_id(id));
        let development = match config.get("development") {
            None => Some(false),
            Some(on) => on.as_bool(),
        };
        let version = match config.pointer("/app/version") {
            None => Some(None),
            given => text(given).filter(|v| !v.is_empty()).map(Some),
        };
        let (Some(plugin), Some(name), Some(bundle_id), Some(version), Some(development)) =
            (plugin, name, bundle_id, version, development)
        else {
            return Err(InvalidConfig);
        };
        Ok(Self::Single {
            name,
            bundle_id,
            plugin,
            version,
            development,
        })
    }

    /// The mode of the app whose executable is in `dir`: its config there, or notcho without one.
    /// A config that can't be read is invalid.
    pub fn beside(dir: &Path) -> Result<Self, InvalidConfig> {
        match std::fs::read(dir.join(CONFIG_NAME)) {
            Ok(config) => Self::read(Some(&config)),
            Err(e) if e.kind() == ErrorKind::NotFound => Self::read(None),
            Err(_) => Err(InvalidConfig),
        }
    }

    /// The name the tray icon, Settings and About use.
    pub fn name(&self) -> &str {
        match self {
            Self::Shared => NOTCHO,
            Self::Single { name, .. } => name,
        }
    }

    /// The app's own id: its data folder's name, and the one its second launch finds it by.
    pub fn id(&self) -> &str {
        match self {
            Self::Shared => NOTCHO,
            Self::Single { bundle_id, .. } => bundle_id,
        }
    }

    /// The version About shows: a standalone app's own `app.version`, else `runtime`'s, notcho's.
    pub fn version<'a>(&'a self, runtime: &'a str) -> &'a str {
        match self {
            Self::Single {
                version: Some(version),
                ..
            } => version,
            _ => runtime,
        }
    }

    /// Installs, uninstalls and orders plugins: Install Plugin…, opened packages, Uninstall….
    pub fn manages_plugins(&self) -> bool {
        *self == Self::Shared
    }

    /// Has the developer connection `notcho dev` side-loads through (spec §13.4): notcho, and a
    /// standalone app's development build.
    pub fn has_developer_connection(&self) -> bool {
        self.manages_plugins() || self.is_development_build()
    }

    /// A standalone app's development build, which hosts its own plugin and takes no part in the
    /// hosting handoff.
    pub fn is_development_build(&self) -> bool {
        matches!(
            self,
            Self::Single {
                development: true,
                ..
            }
        )
    }

    /// Shows the onboarding before offering its bundled plugin (`onboarding::Onboarding`): notcho
    /// does, a standalone app offers its own at once.
    pub fn onboards(&self) -> bool {
        self.manages_plugins()
    }

    /// Offers its bundled plugin whenever it isn't installed, even once declined (`install_bundled`'s
    /// `again`): a standalone app has nothing else to show. notcho offers Focus once.
    pub fn offers_plugin_again(&self) -> bool {
        !self.manages_plugins()
    }

    /// The package the app offers at launch, beside its executable in `dir`: notcho's Focus, or a
    /// standalone app's own plugin.
    pub fn bundled_plugin(&self, dir: &Path) -> PathBuf {
        let file = match self {
            Self::Shared => FOCUS,
            Self::Single { plugin, .. } => &plugin[PLUGINS.len()..],
        };
        dir.join(PLUGINS).join(file)
    }

    /// The plugin the app hands to the host in the hosting handoff (spec §15.8): a standalone
    /// app's own; notcho hands none over.
    pub fn handoff_package(&self, dir: &Path) -> Option<PathBuf> {
        (!self.manages_plugins()).then(|| self.bundled_plugin(dir))
    }

    /// Settings' title: `<name> Settings`.
    pub fn settings_title(&self, text: &HostText) -> String {
        match self {
            Self::Shared => text.say("settings-title"),
            Self::Single { name, .. } => {
                text.render(&Message::new("settings-title-app").arg("app", name.as_str()))
            }
        }
    }
}

/// A file of its own in `Plugins/`, so the config can't name a file elsewhere.
fn is_package_path(path: &str) -> bool {
    path.strip_prefix(PLUGINS)
        .and_then(|name| name.strip_suffix(PACKAGE))
        .is_some_and(|stem| !stem.is_empty() && !stem.contains(['/', '\\', ':']))
}

/// A bundle id the manifest's `app.bundleId` would take: reverse DNS of letters, digits and
/// hyphens, so it is safe as a folder name, and none of notcho's or Apple's.
fn is_bundle_id(id: &str) -> bool {
    bundle_id_problem(id).is_none()
}
