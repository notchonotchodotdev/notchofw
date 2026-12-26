//! The presentation manager (spec §9): which plugins are active and, from that, who owns the
//! compact slots and which pages the expanded panel holds. Pure logic: time comes in as the
//! core's monotonic `now`, and a deferred change names the deadline at which to call
//! [`Registry::flush`].

use std::cmp::Reverse;
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use notcho_protocol::manifest::{Category, Presentation};

mod alerts;
mod frames;
mod stage;
mod visibility;

pub use alerts::{Alerts, Grant, Granted, Refusal, Request, Wait, alert_duration};
pub use frames::{FRAME_INTERVAL, Frames, Sequence};
pub use stage::{Stage, Staged};
pub use visibility::{Lifecycle, Visible, lifecycle};

/// The plugins on the stage, each with its copy's number ([`Registry::copies`]).
pub type Copies = BTreeMap<String, u64>;

/// The plugins whose copy left the stage between `before` and `after`, and those whose copy
/// joined it, in id order: a reload's plugin is in both.
#[must_use]
pub fn left_and_joined<'a>(before: &'a Copies, after: &'a Copies) -> (Vec<&'a str>, Vec<&'a str>) {
    let gone = |from: &'a Copies, to: &Copies| {
        let gone = from.iter().filter(|(id, copy)| to.get(*id) != Some(*copy));
        gone.map(|(id, _)| id.as_str()).collect()
    };
    (gone(before, after), gone(after, before))
}

/// A loaded, enabled plugin as the presentation manager sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plugin {
    pub id: String,
    pub category: Category,
    pub presentation: Presentation,
    /// Whether the plugin defines an `expanded` component, which gives it a page (§9.2).
    pub has_page: bool,
    /// Whether the manifest declares `notch.alert` and the user granted it (§9.4).
    pub may_alert: bool,
}

/// Why a plugin does or doesn't own the compact slots (§16).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ownership {
    /// It owns them.
    Owner,
    /// It isn't active.
    Inactive,
    /// `by`, the owner, comes first in the priority order.
    OutRanked { by: String },
}

/// What a `setActive` request did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetActive {
    /// The plugin's active state changed.
    Applied,
    /// Nothing changed: the plugin was already in that state, is persistent, or isn't loaded.
    Unchanged,
    /// Over the rate limit: the latest request waits until [`Registry::flush`] at `until`.
    Deferred { until: Duration },
}

/// The priority a category gives a plugin the user hasn't ordered (§9.3).
#[must_use]
pub fn default_priority(category: Category) -> u8 {
    match category {
        Category::Alert => 90,
        Category::Media => 50,
        Category::Progress => 40,
        Category::Widget => 20,
        Category::Ambient => 10,
    }
}

/// `setActive` changes a plugin may make per [`RATE_WINDOW`] (§9.3).
const RATE_LIMIT: usize = 10;
const RATE_WINDOW: Duration = Duration::from_secs(1);

/// A priority as [`Registry::priority`] gives it: the user's order, then the category.
pub(crate) type Priority = (usize, Reverse<u8>);

/// The loaded plugins and their active state (§9.3).
#[derive(Debug, Default)]
pub struct Registry {
    plugins: BTreeMap<String, Entry>,
    /// Counts activations, so a higher stamp means more recently activated.
    activations: u64,
    /// The user's priority order from Settings, highest first.
    user_order: Vec<String>,
    /// Counts loads, so each copy of a plugin on the stage has its own number.
    loads: u64,
}

#[derive(Debug)]
struct Entry {
    plugin: Plugin,
    /// The plugin's last applied `setActive`.
    requested: bool,
    /// The latest request the rate limit holds back.
    pending: Option<bool>,
    /// When the last [`RATE_LIMIT`] changes were applied, oldest first.
    changes: VecDeque<Duration>,
    /// The [`Registry::activations`] stamp of the plugin's last activation; 0 if never.
    activated: u64,
    /// Whether it rendered a frame since it loaded, or was added with its page.
    rendered: bool,
    /// The [`Registry::loads`] stamp of the copy that loaded last.
    copy: u64,
}

impl Entry {
    fn is_active(&self) -> bool {
        self.requested || self.plugin.presentation == Presentation::Persistent
    }

    /// Records a change at `now` if the rate limit allows one, or says when it will.
    fn admit(&mut self, now: Duration) -> Result<(), Duration> {
        self.changes
            .retain(|&change| now.saturating_sub(change) < RATE_WINDOW);
        match self.changes.front() {
            Some(&oldest) if self.changes.len() >= RATE_LIMIT => Err(oldest + RATE_WINDOW),
            _ => {
                self.changes.push_back(now);
                Ok(())
            }
        }
    }
}

impl Registry {
    /// Loads `plugin`. A new copy in the place of one with the same id (a hot reload, an update)
    /// keeps its active state, rate limit and page until its first frame says whether it has one.
    /// A persistent plugin is activated now.
    pub fn add(&mut self, plugin: Plugin) {
        self.loads += 1;
        if let Some(entry) = self.plugins.get_mut(&plugin.id) {
            entry.copy = self.loads;
            let has_page = entry.plugin.has_page;
            entry.plugin = Plugin { has_page, ..plugin };
            entry.pending = None;
            entry.rendered = false;
            return;
        }
        let mut entry = Entry {
            rendered: plugin.has_page,
            plugin,
            requested: false,
            pending: None,
            changes: VecDeque::new(),
            activated: 0,
            copy: self.loads,
        };
        if entry.is_active() {
            self.activations += 1;
            entry.activated = self.activations;
        }
        self.plugins.insert(entry.plugin.id.clone(), entry);
    }

    /// A loaded plugin rendered a frame; one with its `expanded` slot gives it a page. Its first
    /// frame decides whether it has one, so a new copy without a page loses its old copy's.
    pub fn rendered(&mut self, id: &str, page: bool) {
        if let Some(entry) = self.plugins.get_mut(id) {
            entry.plugin.has_page = page || (entry.rendered && entry.plugin.has_page);
            entry.rendered = true;
        }
    }

    /// Whether plugin `id` rendered since it loaded, so whether it has a page is known.
    pub(crate) fn has_rendered(&self, id: &str) -> bool {
        self.plugins.get(id).is_some_and(|entry| entry.rendered)
    }

    /// The user granted or revoked `notch.alert` in Settings; a plugin not loaded reads its
    /// grants when it loads.
    pub fn set_may_alert(&mut self, id: &str, may_alert: bool) {
        if let Some(entry) = self.plugins.get_mut(id) {
            entry.plugin.may_alert = may_alert;
        }
    }

    /// Unloads the plugin: it crashed, was disabled or uninstalled.
    pub fn remove(&mut self, id: &str) {
        self.plugins.remove(id);
    }

    /// `notch.setActive(on)` from plugin `id` at `now`. Over the rate limit the request replaces
    /// any earlier held-back one, so only the latest is applied.
    pub fn set_active(&mut self, id: &str, on: bool, now: Duration) -> SetActive {
        match self.plugins.get_mut(id) {
            Some(entry) if entry.plugin.presentation == Presentation::OnDemand => {
                entry.pending = Some(on);
                self.flush(id, now)
            }
            _ => SetActive::Unchanged,
        }
    }

    /// Applies plugin `id`'s held-back request, if the rate limit now allows it.
    pub fn flush(&mut self, id: &str, now: Duration) -> SetActive {
        let Self {
            plugins,
            activations,
            ..
        } = self;
        let Some(entry) = plugins.get_mut(id) else {
            return SetActive::Unchanged;
        };
        let Some(on) = entry.pending.filter(|&on| on != entry.requested) else {
            entry.pending = None;
            return SetActive::Unchanged;
        };
        if let Err(until) = entry.admit(now) {
            return SetActive::Deferred { until };
        }
        entry.pending = None;
        entry.requested = on;
        if on {
            *activations += 1;
            entry.activated = *activations;
        }
        SetActive::Applied
    }

    /// Each loaded plugin with its copy's number: a new copy in a plugin's place gets a new one,
    /// so whoever tells developers which plugins are on the stage can tell a reload (§13.4, §16).
    #[must_use]
    pub fn copies(&self) -> Copies {
        let copies = self
            .plugins
            .iter()
            .map(|(id, entry)| (id.clone(), entry.copy));
        copies.collect()
    }

    /// The loaded plugin with this id.
    #[must_use]
    pub fn plugin(&self, id: &str) -> Option<&Plugin> {
        self.plugins.get(id).map(|entry| &entry.plugin)
    }

    #[must_use]
    pub fn is_active(&self, id: &str) -> bool {
        self.plugins.get(id).is_some_and(Entry::is_active)
    }

    /// The active plugins, most recently activated first.
    #[must_use]
    pub fn active(&self) -> Vec<&str> {
        let mut active: Vec<&Entry> = self.plugins.values().filter(|e| e.is_active()).collect();
        active.sort_by_key(|entry| Reverse(entry.activated));
        ids(active)
    }

    /// The user's priority order from Settings, highest first.
    pub fn set_user_order(&mut self, order: Vec<String>) {
        self.user_order = order;
    }

    /// Every loaded plugin, highest priority first.
    #[must_use]
    pub fn by_priority(&self) -> Vec<&str> {
        ids(self.ranked())
    }

    /// Every loaded plugin, highest priority first.
    fn ranked(&self) -> Vec<&Entry> {
        let mut plugins: Vec<&Entry> = self.plugins.values().collect();
        plugins.sort_by(|a, b| self.rank(a).cmp(&self.rank(b)));
        plugins
    }

    /// The sort key for [`Self::ranked`]: the plugin's priority, then the most recently
    /// activated, then the id so the order is total.
    fn rank<'a>(&self, entry: &'a Entry) -> (Priority, Reverse<u64>, &'a str) {
        let id = entry.plugin.id.as_str();
        (self.priority_of(entry), Reverse(entry.activated), id)
    }

    /// Plugin `id`'s priority, where less is higher: unlike [`Self::by_priority`], equals tie.
    pub(crate) fn priority(&self, id: &str) -> Option<Priority> {
        self.plugins.get(id).map(|entry| self.priority_of(entry))
    }

    /// The user's order, then those the user hasn't ordered by category.
    fn priority_of(&self, entry: &Entry) -> Priority {
        let id = entry.plugin.id.as_str();
        let ordered = self.user_order.iter().position(|ordered| ordered == id);
        (
            ordered.unwrap_or(usize::MAX),
            Reverse(default_priority(entry.plugin.category)),
        )
    }

    /// The plugin whose components fill the compact slots: the active plugin with the highest
    /// priority. `None` leaves the slots empty, so nothing covers the menu bar.
    #[must_use]
    pub fn compact_owner(&self) -> Option<&str> {
        self.ranked()
            .into_iter()
            .find(|entry| entry.is_active())
            .map(|entry| entry.plugin.id.as_str())
    }

    /// Why plugin `id` does or doesn't own the compact slots; `None` if it isn't loaded.
    #[must_use]
    pub fn ownership(&self, id: &str) -> Option<Ownership> {
        let entry = self.plugins.get(id)?;
        Some(match self.compact_owner() {
            _ if !entry.is_active() => Ownership::Inactive,
            Some(owner) if owner != id => Ownership::OutRanked {
                by: owner.to_owned(),
            },
            _ => Ownership::Owner,
        })
    }

    /// The expanded panel's pages, as plugin ids: active plugins by priority, then inactive ones
    /// (§9.2).
    #[must_use]
    pub fn pages(&self) -> Vec<&str> {
        let mut pages: Vec<&Entry> = self
            .ranked()
            .into_iter()
            .filter(|e| e.plugin.has_page)
            .collect();
        pages.sort_by_key(|entry| !entry.is_active());
        ids(pages)
    }

    /// The page the panel opens on: the compact owner's, or the first.
    #[must_use]
    pub fn opening_page(&self) -> Option<&str> {
        let pages = self.pages();
        self.compact_owner()
            .filter(|owner| pages.contains(owner))
            .or_else(|| pages.first().copied())
    }
}

fn ids(entries: Vec<&Entry>) -> Vec<&str> {
    entries
        .into_iter()
        .map(|entry| entry.plugin.id.as_str())
        .collect()
}
