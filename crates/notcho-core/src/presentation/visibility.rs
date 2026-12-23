//! Visibility (spec §9.5): which slots are visible, and the mounts, unmounts, `onExpand` and
//! `onCollapse` calls that take plugins from one view to the next.

use notcho_protocol::state::NotchState;
use notcho_protocol::tree::Slot;

/// What the notch shows: the compact owner's compact slots, or the panel's page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Visible<'a> {
    /// The plugin whose compact slots are visible.
    pub compact: Option<&'a str>,
    /// The plugin whose page is visible.
    pub page: Option<&'a str>,
}

impl<'a> Visible<'a> {
    /// What `state` shows, given the compact owner and the page the panel is on. The page stays
    /// visible while the panel collapses, so its content animates out; hidden shows nothing.
    #[must_use]
    pub fn of(state: NotchState, compact_owner: Option<&'a str>, page: Option<&'a str>) -> Self {
        match state {
            NotchState::Hidden => Self::default(),
            NotchState::Idle | NotchState::Peek => Self {
                compact: compact_owner,
                page: None,
            },
            NotchState::Expanding { .. } | NotchState::Expanded { .. } | NotchState::Collapsing => {
                Self {
                    compact: None,
                    page,
                }
            }
        }
    }

    /// Whether `plugin`'s component for `slot` is visible.
    #[must_use]
    pub fn shows(self, plugin: &str, slot: Slot) -> bool {
        let owner = if slot == Slot::Expanded {
            self.page
        } else {
            self.compact
        };
        owner == Some(plugin)
    }
}

/// A call the core makes into a plugin when what is visible changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lifecycle {
    /// Mount the plugin's component for the slot.
    Mount(String, Slot),
    /// Unmount it, running its effects' cleanups.
    Unmount(String, Slot),
    /// `onExpand`: the plugin's page became visible.
    Expand(String),
    /// `onCollapse`: the plugin's page stopped being visible.
    Collapse(String),
}

const COMPACT: [Slot; 2] = [Slot::CompactLeading, Slot::CompactTrailing];

/// The calls that take plugins from `before` to `after`, in order: everything that stops being
/// visible ends before anything new starts, and a page collapses before it unmounts and
/// expands after it mounts.
#[must_use]
pub fn lifecycle(before: Visible, after: Visible) -> Vec<Lifecycle> {
    let mut calls = Vec::new();
    if before.page != after.page
        && let Some(page) = before.page
    {
        calls.push(Lifecycle::Collapse(page.to_owned()));
        calls.push(Lifecycle::Unmount(page.to_owned(), Slot::Expanded));
    }
    if before.compact != after.compact {
        if let Some(owner) = before.compact {
            calls.extend(COMPACT.map(|slot| Lifecycle::Unmount(owner.to_owned(), slot)));
        }
        if let Some(owner) = after.compact {
            calls.extend(COMPACT.map(|slot| Lifecycle::Mount(owner.to_owned(), slot)));
        }
    }
    if before.page != after.page
        && let Some(page) = after.page
    {
        calls.push(Lifecycle::Mount(page.to_owned(), Slot::Expanded));
        calls.push(Lifecycle::Expand(page.to_owned()));
    }
    calls
}
