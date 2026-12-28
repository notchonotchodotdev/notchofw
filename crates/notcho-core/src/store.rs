//! The in-app store (ADR 0032 §8, spec §13.6): the marketplace's signed catalog, fetched when the
//! store opens and kept until it expires, its listings as Settings shows them, and their search.
//! The [`crate::manager::Manager`] fetches the catalog and the packages through
//! [`crate::updates::Updates`], and installs a package through the usual permission prompt; the
//! decisions are the pure functions here. Without a marketplace key the host ships, the store is
//! unavailable: unverified listings are never shown.

use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use notcho_protocol::manifest::{Version, engines_include};
use serde::{Deserialize, Serialize};

use crate::catalog::{CatalogError, CatalogFile, Listing, Unread, seconds};
use crate::feed::Release;
use crate::l10n::{self, Message};
use crate::signature::PublicKey;

/// The marketplaces whose keys this notcho ships, by name and key (`ed25519:` and base64url): the
/// keys that sign the catalog, countersign packages and revoke keys (ADR 0031, ADR 0032 §13). The
/// first marketplace key is added here when the marketplace's KMS key exists, with the offline
/// second key beside it; until then the store is unavailable and no countersignature is named.
pub const MARKETPLACE_KEYS: &[(&str, &str)] = &[];

/// `keys` as the installer takes them.
///
/// # Panics
///
/// If one of `keys` isn't a key: a mistake in [`MARKETPLACE_KEYS`] a test catches.
#[must_use]
pub fn marketplaces(keys: &[(&str, &str)]) -> Vec<(String, PublicKey)> {
    keys.iter()
        .map(|(name, key)| ((*name).to_owned(), key.parse().expect("a marketplace key")))
        .collect()
}

/// A listing of the catalog with what the store shows of it. The marketplace may add the
/// optional fields to each listing; they are signed with the rest of the catalog.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StoreListing {
    #[serde(flatten)]
    pub listing: Listing,
    pub name: Option<String>,
    pub summary: Option<String>,
    pub category: Option<String>,
    /// The developer's verified domain.
    pub domain: Option<String>,
    /// The average rating, 1 to 5.
    pub rating: Option<f64>,
    /// The permissions its manifest asks for, by their manifest names.
    #[serde(default)]
    pub permissions: Vec<String>,
}

impl StoreListing {
    /// Whether `text` (lowercased, trimmed) is in its id, name or summary.
    fn matches(&self, text: &str) -> bool {
        let fields = [
            Some(&self.listing.id),
            self.name.as_ref(),
            self.summary.as_ref(),
        ];
        fields
            .into_iter()
            .flatten()
            .any(|field| field.to_lowercase().contains(text))
    }
}

/// A verified catalog's listings.
#[derive(Debug, Clone, PartialEq)]
pub struct Shelf {
    /// The marketplace whose key signed it.
    pub marketplace: String,
    /// When it stops being trusted, in seconds since 1970 (UTC).
    pub expires: u64,
    pub listings: Vec<StoreListing>,
}

impl Shelf {
    /// Reads and verifies a catalog (see [`CatalogFile::verify`]) and its listings' store fields.
    pub fn read(
        bytes: &[u8],
        marketplaces: &[(String, PublicKey)],
        now: SystemTime,
    ) -> Result<Self, CatalogError> {
        let file = CatalogFile::parse(bytes)?;
        let catalog = file.verify(marketplaces, now)?;
        let listings = Vec::<StoreListing>::deserialize(&file.catalog["listings"])
            .map_err(|e| CatalogError::Unread(Unread::Malformed(format!("listings: {e}"))))?;
        Ok(Self {
            marketplace: catalog.marketplace,
            expires: catalog.expires,
            listings,
        })
    }

    /// Whether it is still trusted at `now`.
    #[must_use]
    pub fn fresh(&self, now: SystemTime) -> bool {
        seconds(now) < self.expires
    }

    /// The listings whose id, name or summary has `text` (any case; an empty `text` has every
    /// one), in `category` when given, that a notcho of `host` version can run, in the catalog's
    /// order.
    #[must_use]
    pub fn search(&self, text: &str, category: Option<&str>, host: &str) -> Vec<&StoreListing> {
        let text = text.trim().to_lowercase();
        self.listings
            .iter()
            .filter(|l| engines_include(&l.listing.release.notcho, host))
            .filter(|l| category.is_none_or(|c| l.category.as_deref() == Some(c)))
            .filter(|l| l.matches(&text))
            .collect()
    }

    /// The categories its listings name, sorted, each once.
    #[must_use]
    pub fn categories(&self) -> Vec<String> {
        let names: BTreeSet<&String> = self
            .listings
            .iter()
            .filter_map(|l| l.category.as_ref())
            .collect();
        names.into_iter().cloned().collect()
    }

    /// The listing of `plugin`.
    #[must_use]
    pub fn find(&self, plugin: &str) -> Option<&StoreListing> {
        self.listings.iter().find(|l| l.listing.id == plugin)
    }
}

/// What the store's button offers for a listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StoreAction {
    Install,
    /// An older version is installed.
    Update,
    /// This version or a newer one is installed: no button.
    Installed,
}

impl StoreAction {
    /// The action for a listing of `version` when `installed` is.
    #[must_use]
    pub fn of(version: &str, installed: Option<&Version>) -> Self {
        match (installed, Version::parse(version)) {
            (None, _) => Self::Install,
            (Some(installed), Ok(listed)) if listed > *installed => Self::Update,
            (Some(_), _) => Self::Installed,
        }
    }
}

/// Where the store is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StoreState {
    /// Never opened, or forgotten.
    Closed,
    Loading,
    /// This notcho ships no marketplace key, or checks nothing over the network.
    Unavailable,
    /// The catalog didn't arrive or wasn't trusted: `error` says why. Opening it again retries.
    Failed,
    Ready,
}

/// One listing as Settings shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreItem {
    pub id: String,
    /// Its name, else its id.
    pub name: String,
    pub summary: Option<String>,
    pub category: Option<String>,
    pub domain: Option<String>,
    pub rating: Option<f64>,
    pub version: String,
    pub permissions: Vec<String>,
    /// The version installed, if any.
    pub installed: Option<String>,
    pub action: StoreAction,
}

/// The store as the hosts show it: the `StoreObserver`'s JSON (spec §14.1).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreView {
    pub state: StoreState,
    /// Why it failed, for the user.
    pub error: Option<String>,
    /// The marketplace that verified the listings: their badge.
    pub marketplace: Option<String>,
    pub query: String,
    pub category: Option<String>,
    pub categories: Vec<String>,
    /// The listings the query and category have.
    pub listings: Vec<StoreItem>,
}

#[derive(Debug, Clone, PartialEq)]
enum Shown {
    Closed,
    Loading,
    Unavailable,
    Failed(Message),
    Ready(Shelf),
}

/// The store's state in the core: the catalog, the search, and the downloads in flight.
#[derive(Debug)]
pub struct Store {
    shown: Shown,
    query: String,
    category: Option<String>,
    /// The packages being downloaded to install, by plugin.
    downloads: BTreeMap<String, Release>,
    /// Moves on every change, so the hosts are told only of changes.
    revision: u64,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            shown: Shown::Closed,
            query: String::new(),
            category: None,
            downloads: BTreeMap::new(),
            revision: 0,
        }
    }
}

impl Store {
    /// Whether opening the store must fetch the catalog at `now`: it isn't loading, nor holds one
    /// still fresh.
    #[must_use]
    pub fn wants_catalog(&self, now: SystemTime) -> bool {
        match &self.shown {
            Shown::Loading => false,
            Shown::Ready(shelf) => !shelf.fresh(now),
            Shown::Closed | Shown::Unavailable | Shown::Failed(_) => true,
        }
    }

    pub fn loading(&mut self) {
        self.show(Shown::Loading);
    }

    pub fn unavailable(&mut self) {
        self.show(Shown::Unavailable);
    }

    pub fn failed(&mut self, why: Message) {
        self.show(Shown::Failed(why));
    }

    /// The catalog arrived, or (`Err`) why it didn't.
    pub fn arrived(&mut self, shelf: Result<Shelf, Message>) {
        self.show(shelf.map_or_else(Shown::Failed, Shown::Ready));
    }

    /// What the store shows from now on: the listings with `text`, in `category` when given.
    pub fn search(&mut self, text: String, category: Option<String>) {
        (self.query, self.category) = (text, category);
        self.revision += 1;
    }

    /// The listing of `plugin` in the catalog, while one is shown.
    #[must_use]
    pub fn listing(&self, plugin: &str) -> Option<&StoreListing> {
        match &self.shown {
            Shown::Ready(shelf) => shelf.find(plugin),
            _ => None,
        }
    }

    /// `release` of `plugin` is being downloaded to install.
    pub fn downloading(&mut self, plugin: &str, release: Release) {
        self.downloads.insert(plugin.to_owned(), release);
    }

    /// The release of `plugin` that was being downloaded, now that its answer came.
    pub fn downloaded(&mut self, plugin: &str) -> Option<Release> {
        self.downloads.remove(plugin)
    }

    /// Forgets the fetches in flight: their answers match nothing when they come.
    pub fn forget(&mut self) {
        self.downloads.clear();
        if self.shown == Shown::Loading {
            self.show(Shown::Closed);
        }
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The store for a notcho of `host` version, `installed` saying which version of a plugin is.
    #[must_use]
    pub fn view(&self, host: &str, installed: &dyn Fn(&str) -> Option<Version>) -> StoreView {
        let (state, error, shelf) = match &self.shown {
            Shown::Closed => (StoreState::Closed, None, None),
            Shown::Loading => (StoreState::Loading, None, None),
            Shown::Unavailable => (StoreState::Unavailable, None, None),
            Shown::Failed(why) => (StoreState::Failed, Some(l10n::render(why)), None),
            Shown::Ready(shelf) => (StoreState::Ready, None, Some(shelf)),
        };
        let listings = shelf.map_or_else(Vec::new, |shelf| {
            let found = shelf.search(&self.query, self.category.as_deref(), host);
            found.into_iter().map(|l| item(l, installed)).collect()
        });
        StoreView {
            state,
            error,
            marketplace: shelf.map(|s| s.marketplace.clone()),
            query: self.query.clone(),
            category: self.category.clone(),
            categories: shelf.map_or_else(Vec::new, Shelf::categories),
            listings,
        }
    }

    fn show(&mut self, shown: Shown) {
        self.shown = shown;
        self.revision += 1;
    }
}

fn item(listing: &StoreListing, installed: &dyn Fn(&str) -> Option<Version>) -> StoreItem {
    let id = &listing.listing.id;
    let version = &listing.listing.release.version;
    let installed = installed(id);
    StoreItem {
        id: id.clone(),
        name: listing.name.clone().unwrap_or_else(|| id.clone()),
        summary: listing.summary.clone(),
        category: listing.category.clone(),
        domain: listing.domain.clone(),
        rating: listing.rating,
        version: version.clone(),
        permissions: listing.permissions.clone(),
        action: StoreAction::of(version, installed.as_ref()),
        installed: installed.map(|v| v.to_string()),
    }
}

/// Why a listing wasn't installed from the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The catalog shown has no listing of this plugin.
    NotListed(String),
}

impl StoreError {
    /// What went wrong, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::NotListed(plugin) => {
                Message::new("store-not-listed").arg("plugin", plugin.as_str())
            }
        }
    }
}
