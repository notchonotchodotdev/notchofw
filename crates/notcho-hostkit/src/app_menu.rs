//! The notification-area icon's menu (spec §15.6): `NotchoHostKit`'s `AppMenu` and `CoreCommand`,
//! as the full app has them, without the developer mode the Windows and Linux hosts don't have yet.

use crate::host_text::HostText;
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
}

impl CoreCommand {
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
pub enum MenuItem {
    /// Enables or disables the plugin.
    Plugin(InstalledPlugin),
    NoPlugins,
    Separator,
    Settings,
    InstallPlugin,
    About,
    Quit,
}

impl MenuItem {
    /// One toggle per plugin, in the order given, then the app's items. `plugins` is `None` while
    /// the list isn't known, which leaves the plugin section out rather than claim there are none.
    pub fn items(plugins: Option<&[InstalledPlugin]>) -> Vec<Self> {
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
            Self::About,
            Self::Separator,
            Self::Quit,
        ];
        section.into_iter().flatten().chain(app).collect()
    }

    /// Empty for a separator.
    pub fn title(&self, text: &HostText) -> String {
        match self {
            Self::Plugin(plugin) => plugin.name.clone(),
            Self::NoPlugins => text.say("menu-no-plugins"),
            Self::Separator => String::new(),
            Self::Settings => text.say("menu-settings"),
            Self::InstallPlugin => text.say("menu-install-plugin"),
            Self::About => text.say("menu-about"),
            Self::Quit => text.say("menu-quit"),
        }
    }

    pub fn is_checked(&self) -> bool {
        matches!(self, Self::Plugin(plugin) if plugin.enabled)
    }

    /// No Plugins Installed only says so.
    pub fn is_enabled(&self) -> bool {
        *self != Self::NoPlugins
    }

    /// What choosing it asks the core; `None` for the items the shell handles itself.
    pub fn command(&self) -> Option<CoreCommand> {
        match self {
            Self::Plugin(plugin) => Some(CoreCommand::set_enabled(!plugin.enabled, &plugin.id)),
            _ => None,
        }
    }
}
