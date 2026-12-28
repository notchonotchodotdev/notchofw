//! The notification-area icon's menu (spec §15.6): `NotchoHostKit`'s `AppMenu` and `CoreCommand`,
//! as the full app and a standalone app (spec §15.8) have them, without the app's own updater the
//! Windows and Linux hosts don't have yet.

use crate::app_mode::AppMode;
use crate::host_text::{HostText, Message};
use crate::plugin_settings::InstalledPlugin;

/// A change the app shell asks the core for, by the core's command it maps to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreCommand {
    Enable(String),
    Disable(String),
    Uninstall(String),
    /// `Core::grant`: the whole granted set, by manifest names.
    Grant {
        plugin: String,
        permissions: Vec<String>,
    },
    /// `Core::set_setting`: `value` is JSON as the settings file stores it.
    SetSetting {
        key: String,
        value: String,
    },
    /// `Core::check_for_updates`: the installed plugins' update feeds, now (spec §13.6).
    CheckForUpdates,
    /// `Core::open_store`: the in-app store's catalog, unless one still fresh is shown.
    OpenStore,
    /// `Core::search_store`.
    SearchStore {
        text: String,
        category: Option<String>,
    },
    /// `Core::install_from_store`: installs or updates the plugin from the store.
    InstallFromStore(String),
    /// `Core::open_license`: the paid plugin's page to buy it, or to restore a purchase.
    OpenLicense {
        plugin: String,
        restore: bool,
    },
}

impl CoreCommand {
    /// Turns the `developerConnection` setting on or off.
    pub fn developer_connection(on: bool) -> Self {
        Self::SetSetting {
            key: "developerConnection".to_owned(),
            value: on.to_string(),
        }
    }

    pub fn set_enabled(on: bool, plugin: &str) -> Self {
        let plugin = plugin.to_owned();
        if on {
            Self::Enable(plugin)
        } else {
            Self::Disable(plugin)
        }
    }
}

/// An item of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "a menu holds a few items, each made once per list the core reports"
)]
pub enum MenuItem {
    /// Enables or disables the plugin.
    Plugin(InstalledPlugin),
    NoPlugins,
    Separator,
    Settings,
    InstallPlugin,
    /// Checks the installed plugins' update feeds now; a notice says what came of it.
    CheckForPluginUpdates,
    /// A standalone app's plugin, not installed: asks for it again (spec §15.8).
    EnablePlugin,
    About,
    /// Turns the developer connection on or off; checked while it is on (spec §13.4).
    DeveloperMode(bool),
    Quit,
}

impl MenuItem {
    /// One toggle per plugin, in the order given, then the app's items. `plugins` is `None` while
    /// the list isn't known, which leaves the plugin section out rather than claim there are none.
    pub fn items(plugins: Option<&[InstalledPlugin]>) -> Vec<Self> {
        Self::items_in(plugins, &AppMode::Shared, false)
    }

    /// The menu of the app `mode`, `developer_mode` the `developerConnection` setting. A
    /// standalone app has no Install Plugin…, and Developer Mode only in a development build; its
    /// plugin section toggles only the other apps' plugins it hosts, after Enable `<name>`… while
    /// the list says its own isn't installed, and its own while disabled (by a block, ADR 0031),
    /// so it can be enabled again.
    pub fn items_in(
        plugins: Option<&[InstalledPlugin]>,
        mode: &AppMode,
        developer_mode: bool,
    ) -> Vec<Self> {
        let developer = mode
            .has_developer_connection()
            .then_some(Self::DeveloperMode(developer_mode));
        if !mode.manages_plugins() {
            let declined = plugins
                .is_some_and(|list| list.iter().all(|p| p.from.is_some()))
                .then_some(Self::EnablePlugin);
            let toggles = plugins
                .unwrap_or_default()
                .iter()
                .filter(|p| p.from.is_some() || !p.enabled)
                .cloned()
                .map(Self::Plugin);
            let section: Vec<Self> = declined.into_iter().chain(toggles).collect();
            let separator = (!section.is_empty()).then_some(Self::Separator);
            let app = [Self::Settings, Self::About];
            return section
                .into_iter()
                .chain(separator)
                .chain(app)
                .chain(developer)
                .chain([Self::Separator, Self::Quit])
                .collect();
        }
        let section = plugins.map(|plugins| match plugins {
            [] => vec![Self::NoPlugins, Self::Separator],
            _ => plugins
                .iter()
                .cloned()
                .map(Self::Plugin)
                .chain([Self::Separator])
                .collect(),
        });
        let app = [
            Self::Settings,
            Self::InstallPlugin,
            Self::CheckForPluginUpdates,
            Self::About,
        ];
        let end = [Self::Separator, Self::Quit];
        section
            .into_iter()
            .flatten()
            .chain(app)
            .chain(developer)
            .chain(end)
            .collect()
    }

    /// Empty for a separator.
    pub fn title(&self, text: &HostText) -> String {
        self.title_in(text, &AppMode::Shared)
    }

    /// The title in the app `mode`: a standalone app's About, Quit and Enable carry its name.
    pub fn title_in(&self, text: &HostText, mode: &AppMode) -> String {
        let named = |message: Message| text.render(&message.arg("app", mode.name()));
        let single = !mode.manages_plugins();
        match self {
            Self::EnablePlugin => named(Message::new("menu-enable-plugin")),
            Self::About if single => named(Message::new("menu-about-app")),
            Self::Quit if single => named(Message::new("menu-quit-app")),
            Self::Plugin(plugin) => plugin.name.clone(),
            Self::NoPlugins => text.say("menu-no-plugins"),
            Self::Separator => String::new(),
            Self::Settings => text.say("menu-settings"),
            Self::InstallPlugin => text.say("menu-install-plugin"),
            Self::CheckForPluginUpdates => text.say("menu-check-for-plugin-updates"),
            Self::About => text.say("menu-about"),
            Self::DeveloperMode(_) => text.say("menu-developer-mode"),
            Self::Quit => text.say("menu-quit"),
        }
    }

    pub fn is_checked(&self) -> bool {
        matches!(self, Self::Plugin(plugin) if plugin.enabled) || *self == Self::DeveloperMode(true)
    }

    /// No Plugins Installed only says so.
    pub fn is_enabled(&self) -> bool {
        *self != Self::NoPlugins
    }

    /// What choosing it asks the core; `None` for the items the shell handles itself.
    pub fn command(&self) -> Option<CoreCommand> {
        match self {
            Self::Plugin(plugin) => Some(CoreCommand::set_enabled(!plugin.enabled, &plugin.id)),
            Self::CheckForPluginUpdates => Some(CoreCommand::CheckForUpdates),
            Self::DeveloperMode(on) => Some(CoreCommand::developer_connection(!on)),
            _ => None,
        }
    }
}
