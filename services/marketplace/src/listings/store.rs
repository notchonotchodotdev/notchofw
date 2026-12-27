//! The `ListingStore` port: what the listing rules keep, beside the account data. The Postgres
//! store and the tests' in-memory fake pass the same contract (`tests/support/listing_contract.rs`).

use crate::ports::BoxFuture;
use crate::store::{Store, StoreResult};

use super::{AppBuild, Kind, Listing, ListingVersion};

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

/// Listings, their versions and app builds.
pub trait ListingStore: Store {
    /// `Conflict` when the id is claimed.
    fn insert_listing<'a>(&'a self, listing: &'a Listing) -> BoxFuture<'a, StoreResult<()>>;
    fn update_listing<'a>(&'a self, listing: &'a Listing) -> BoxFuture<'a, StoreResult<()>>;
    fn listing<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Listing>>>;
    /// The listings with a published version that `query` matches, by name (byte order), then id.
    fn listings<'a>(&'a self, query: &'a ListingQuery) -> BoxFuture<'a, StoreResult<Vec<Listing>>>;
    /// The accounts that verified `domain`, by id.
    fn verified_domain_owners<'a>(
        &'a self,
        domain: &'a str,
    ) -> BoxFuture<'a, StoreResult<Vec<String>>>;

    /// `Conflict` when the listing has that version.
    fn insert_version<'a>(&'a self, version: &'a ListingVersion) -> BoxFuture<'a, StoreResult<()>>;
    fn version<'a>(
        &'a self,
        listing: &'a str,
        version: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<ListingVersion>>>;
    /// The listing's versions, oldest first (by upload time, then version).
    fn versions<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Vec<ListingVersion>>>;

    /// `Conflict` when the version has a build for that OS.
    fn insert_build<'a>(&'a self, build: &'a AppBuild) -> BoxFuture<'a, StoreResult<()>>;
    /// The listing's app builds, by version, then OS.
    fn builds<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<Vec<AppBuild>>>;
}
