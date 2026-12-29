//! The `ListingStore` port: what the listing rules keep, beside the account data. The Postgres
//! store and the tests' in-memory fake pass the same contract (`tests/support/listing_contract.rs`).

use notcho_core::catalog::Block;
use serde::Serialize;

use crate::ports::BoxFuture;
use crate::store::{Store, StoreResult};

use super::{AppBuild, Kind, Listing, ListingVersion, State};

/// Which listings a search returns, a page at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingQuery {
    /// Any of these kinds.
    pub kinds: Vec<Kind>,
    /// Only listings in this category.
    pub category: Option<String>,
    pub offset: i64,
    pub limit: i64,
}

/// A version (or, with `os`, one of its builds) moved from one review state to another: a row of
/// the append-only review log (ADR 0032 §4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Move {
    #[serde(skip)]
    pub listing_id: String,
    #[serde(skip)]
    pub version: String,
    /// The build's OS; none for the package.
    pub os: Option<String>,
    pub from: State,
    pub to: State,
    /// An account id, or [`super::CHECKS_ACTOR`] for the automated checks.
    pub actor: String,
    /// Why it was rejected, or a reviewer's note.
    pub reason: Option<String>,
    pub at: i64,
}

/// Where a published file is (ADR 0032 §3): its hash, size and public path replace the
/// quarantined upload's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub sha256: String,
    pub size: i64,
    pub blob: String,
}

/// A marketplace-signed block of some versions of a listing (ADR 0032 §9's third level), as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionBlock {
    /// The store's, from 1; ignored on insert.
    pub id: i64,
    /// `plugin` is the listing's id.
    pub block: Block,
    /// The reviewer who blocked them.
    pub actor: String,
    pub at: i64,
}

/// What happened to a block after it was made (ADR 0032 §9's process), each at most once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BlockAction {
    /// A second reviewer confirmed it.
    Confirm,
    /// The developer appealed it.
    Appeal,
    /// A reviewer other than the one who blocked kept it, answering the appeal.
    Uphold,
    /// A reviewer lifted it: it leaves the revocation list and the catalog.
    Lift,
}

impl BlockAction {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Confirm => "confirm",
            Self::Appeal => "appeal",
            Self::Uphold => "uphold",
            Self::Lift => "lift",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Confirm, Self::Appeal, Self::Uphold, Self::Lift]
            .into_iter()
            .find(|a| a.as_str() == text)
    }
}

/// A row of a block's append-only history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockEvent {
    #[serde(skip)]
    pub block: i64,
    pub action: BlockAction,
    /// The reviewer's or developer's account id; staff stay unnamed to the developer.
    #[serde(skip)]
    pub actor: String,
    pub reason: String,
    pub at: i64,
    /// A lift's unblock signature (`notcho_core::catalog::Unblock`), signed once as it is taken.
    #[serde(skip)]
    pub unblock: Option<String>,
}

/// Listings, their versions and app builds.
pub trait ListingStore: Store {
    /// `Conflict` when the id is claimed.
    fn insert_listing<'a>(&'a self, listing: &'a Listing) -> BoxFuture<'a, StoreResult<()>>;
    fn update_listing<'a>(&'a self, listing: &'a Listing) -> BoxFuture<'a, StoreResult<()>>;
    fn listing<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Listing>>>;
    /// The listings with a published version that `query` matches and that weren't delisted
    /// (`crate::community`), by name (byte order), then id.
    fn listings<'a>(&'a self, query: &'a ListingQuery) -> BoxFuture<'a, StoreResult<Vec<Listing>>>;
    /// Every listing of `account`, published or not, by name (byte order), then id.
    fn listings_of<'a>(&'a self, account: &'a str) -> BoxFuture<'a, StoreResult<Vec<Listing>>>;
    /// The accounts that verified `domain`, by id.
    fn verified_domain_owners<'a>(
        &'a self,
        domain: &'a str,
    ) -> BoxFuture<'a, StoreResult<Vec<String>>>;

    /// `Conflict` when the listing has that version or a later one ([`super::newer`]), checked
    /// and inserted at once, so of two uploads at once the older can't follow the newer.
    fn insert_version<'a>(&'a self, version: &'a ListingVersion) -> BoxFuture<'a, StoreResult<()>>;
    fn version<'a>(
        &'a self,
        listing: &'a str,
        version: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<ListingVersion>>>;
    /// The listing's versions, oldest first (by upload time, then version).
    fn versions<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Vec<ListingVersion>>>;

    /// `Conflict` when the version has a build for that OS, unless it was rejected: the new one
    /// then replaces it, unclaimed (its log stays).
    fn insert_build<'a>(&'a self, build: &'a AppBuild) -> BoxFuture<'a, StoreResult<()>>;
    /// The listing's app builds, by version, then OS.
    fn builds<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Vec<AppBuild>>>;

    /// Every version in `state`, oldest first (then by listing and version): the review queues.
    fn versions_in(&self, state: State) -> BoxFuture<'_, StoreResult<Vec<ListingVersion>>>;
    /// Every build in `state`, oldest first (then by listing, version and OS).
    fn builds_in(&self, state: State) -> BoxFuture<'_, StoreResult<Vec<AppBuild>>>;
    /// Makes `change` if the version (or build) is still in `change.from`: sets its state and
    /// reason (and its report, when given) and appends `change` to the log, at once. Whether it
    /// did, so of two workers or reviewers, one wins.
    fn transition<'a>(
        &'a self,
        change: &'a Move,
        report: Option<&'a str>,
    ) -> BoxFuture<'a, StoreResult<bool>>;
    /// The log of `version` and its builds, oldest first.
    fn log<'a>(
        &'a self,
        listing: &'a str,
        version: &'a str,
    ) -> BoxFuture<'a, StoreResult<Vec<Move>>>;

    /// Makes `change` (to `published`) if the version (or build) is still in `change.from`: sets
    /// its state and `file` (hash, size and path) and appends `change` to the log, at once. Its
    /// reason and report stay. Whether it did.
    fn publish<'a>(
        &'a self,
        change: &'a Move,
        file: &'a Published,
    ) -> BoxFuture<'a, StoreResult<bool>>;
    /// Keeps `block`; its id.
    fn insert_block<'a>(&'a self, block: &'a VersionBlock) -> BoxFuture<'a, StoreResult<i64>>;
    /// Every block, oldest first.
    fn blocks(&self) -> BoxFuture<'_, StoreResult<Vec<VersionBlock>>>;
    /// Appends `event` unless its block has that action already; whether it did, so of two
    /// reviewers, one wins.
    fn block_event<'a>(&'a self, event: &'a BlockEvent) -> BoxFuture<'a, StoreResult<bool>>;
    /// Every block's history, oldest first.
    fn block_events(&self) -> BoxFuture<'_, StoreResult<Vec<BlockEvent>>>;
    /// Records that the reviewers were reminded of overdue block `block`; whether this call did,
    /// so they are reminded once, by one instance.
    fn remind(&self, block: i64) -> BoxFuture<'_, StoreResult<bool>>;
    /// A number that changes whenever what the catalog or the revocation list is built from
    /// changes: a listing, a version's state or file, a block or its history, a takedown, a
    /// license's revocation. Every instance reads the same one, so each can keep what it built.
    fn generation(&self) -> BoxFuture<'_, StoreResult<i64>>;
    /// Replaces the developer-signed update feed of `listing`.
    fn set_feed<'a>(
        &'a self,
        listing: &'a str,
        feed: &'a str,
        at: i64,
    ) -> BoxFuture<'a, StoreResult<()>>;
    fn feed<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Option<String>>>;
    /// Claims the pending version (or, with `os`, its build) for the automated checks until
    /// `until`, unless another worker's claim lasts past `now`; whether it did, so of several
    /// instances only one scans a file (NOT-532).
    fn claim_check<'a>(
        &'a self,
        listing: &'a str,
        version: &'a str,
        os: Option<&'a str>,
        now: i64,
        until: i64,
    ) -> BoxFuture<'a, StoreResult<bool>>;
}
