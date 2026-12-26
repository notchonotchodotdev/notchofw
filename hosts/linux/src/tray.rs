//! The tray icon's menu as `com.canonical.dbusmenu` serves it beside the StatusNotifierItem
//! (spec §15.6, ADR 0026): notcho-hostkit's `MenuItem::items`, each with an id (the root is 0,
//! item `i` is `i + 1`), its label and how it shows.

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
    /// A plugin's checkmark and whether it is on.
    pub toggle: Option<bool>,
    pub enabled: bool,
}

/// The entries of the app `mode`'s menu.
pub fn entries(items: &[MenuItem], text: &HostText, mode: &AppMode) -> Vec<MenuEntry> {
    items
        .iter()
        .zip(1..)
        .map(|(item, id)| MenuEntry {
            id,
            label: item.title_in(text, mode).replace('_', "__"),
            separator: *item == MenuItem::Separator,
            toggle: matches!(item, MenuItem::Plugin(_)).then(|| item.is_checked()),
            enabled: item.is_enabled(),
        })
        .collect()
}

/// The item a dbusmenu `Event` names by `id`.
pub fn chosen(items: &[MenuItem], id: i32) -> Option<&MenuItem> {
    items.get(usize::try_from(id.checked_sub(1)?).ok()?)
}
