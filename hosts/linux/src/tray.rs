//! The tray icon's menu as `com.canonical.dbusmenu` serves it beside the StatusNotifierItem
//! (spec §15.6, ADR 0026): notcho-hostkit's `MenuItem::items`, each with an id, its label and how
//! it shows. An item's id is its kind's (a plugin's from its id), not its place, since a click may
//! name an item after the menu changed; the root is 0.

use std::hash::{DefaultHasher, Hash, Hasher};

use notcho_hostkit::app_menu::MenuItem;
use notcho_hostkit::app_mode::AppMode;
use notcho_hostkit::host_text::HostText;

/// One item as dbusmenu's `GetLayout` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    pub id: i32,
    /// The label, with `_` doubled, since dbusmenu reads `_` as a mnemonic.
    pub label: String,
    pub separator: bool,
    /// A plugin's or Developer Mode's checkmark and whether it is on.
    pub toggle: Option<bool>,
    pub enabled: bool,
}

/// The entries of the app `mode`'s menu.
pub fn entries(items: &[MenuItem], text: &HostText, mode: &AppMode) -> Vec<MenuEntry> {
    items
        .iter()
        .enumerate()
        .map(|(at, item)| MenuEntry {
            id: id(at, item),
            label: item.title_in(text, mode).replace('_', "__"),
            separator: *item == MenuItem::Separator,
            toggle: matches!(item, MenuItem::Plugin(_) | MenuItem::DeveloperMode(_))
                .then(|| item.is_checked()),
            enabled: item.is_enabled(),
        })
        .collect()
}

/// The item a dbusmenu `Event` names by `id`: none for one no longer in the menu, a separator or
/// a disabled one, which any peer on the session bus could name.
pub fn chosen(items: &[MenuItem], id: i32) -> Option<&MenuItem> {
    items
        .iter()
        .enumerate()
        .find(|(at, item)| self::id(*at, item) == id)
        .map(|(_, item)| item)
        .filter(|item| item.is_enabled() && **item != MenuItem::Separator)
}

/// The first id a plugin's can be: the app's items and the separators are below it.
const PLUGINS: i32 = 1 << 16;

/// The id of `item`, at `at` in the menu: the app's items one each, a separator by its place
/// (none can be clicked), a plugin by its id.
fn id(at: usize, item: &MenuItem) -> i32 {
    match item {
        MenuItem::NoPlugins => 1,
        MenuItem::Settings => 2,
        MenuItem::InstallPlugin => 3,
        MenuItem::EnablePlugin => 4,
        MenuItem::About => 5,
        MenuItem::Quit => 6,
        MenuItem::CheckForPluginUpdates => 7,
        MenuItem::DeveloperMode(_) => 8,
        MenuItem::Separator => 16 + at as i32,
        MenuItem::Plugin(plugin) => {
            // shortcut: two plugin ids hashing alike (about 1 in 2^31 a pair) share one; a
            // counter kept with the menu would rule it out, if that ever matters.
            let mut hash = DefaultHasher::new();
            plugin.id.hash(&mut hash);
            PLUGINS | (hash.finish() as i32 & i32::MAX)
        }
    }
}
