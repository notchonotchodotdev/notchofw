//! Listings, uploads and versions (ADR 0032 §2, §4, §7, §11): one catalog for shared plugins and
//! standalone apps. A listing claims its plugin id, first come first served unless the id falls
//! under a domain another account verified. Its owner uploads signed packages, and app builds for
//! a version; each is checked with `notcho_core`, kept in quarantine under its hash and recorded
//! `pending`. The automated checks ([`Listings::run_checks`]) move it to `in_review` or reject it,
//! and a reviewer approves or rejects it (NOT-479). The publish worker ([`Listings::run_publish`])
//! countersigns what was approved and publishes it, and the marketplace serves its signed catalog,
//! revocation list and the developers' update feeds (NOT-480). The public reads show only what was
//! published.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::accounts::{self, Marketplace, Principal};
use crate::community::CommunityStore;
use crate::ports::{Blobs, Clock, CodeSigning, PortError, Scanner, Signer};
use crate::store::StoreError;

mod blocks;
mod checks;
mod distribution;
mod publish;
mod read;
mod review;
mod source;
pub mod store;
mod upload;
mod write;

pub use blocks::{BlockView, PullInput};
pub use checks::{CHECKS_ACTOR, CLAIM_SECONDS, RULES, known_bad, scan_code};
pub(crate) use distribution::Cache;
pub use distribution::{BlockInput, CATALOG_DAYS, REBUILD_SECONDS};
pub use publish::SIGNER_ACTOR;
pub use review::{Decision, QueueItem, ReviewView};
pub use source::{code_diff, pretty_code};
pub use store::{
    BlockAction, BlockEvent, ListingQuery, ListingStore, Move, Published, VersionBlock,
};
pub use upload::newer;

/// The largest plugin package (spec §12.1).
pub const MAX_PACKAGE: usize = notcho_core::package::MAX_COMPRESSED as usize;
/// The largest standalone app build (ADR 0032, Decisions 8).
pub const MAX_BUILD: usize = 200 * 1024 * 1024;
/// Listings per search page.
pub const PAGE_SIZE: i64 = 50;
/// The systems an app build is for.
pub const OSES: [&str; 3] = ["macos", "windows", "linux"];

/// What a listing offers (ADR 0032 §11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A `.notchoplugin` for notcho.app.
    Plugin,
    /// Standalone app builds.
    App,
    Both,
}

impl Kind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plugin => "plugin",
            Self::App => "app",
            Self::Both => "both",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Plugin, Self::App, Self::Both]
            .into_iter()
            .find(|kind| kind.as_str() == text)
    }

    /// The kinds a filter for this kind matches: a listing of both kinds matches either.
    fn matching(self) -> Vec<Self> {
        match self {
            Self::Both => vec![Self::Both],
            kind => vec![kind, Self::Both],
        }
    }
}

/// Where a version or a build is in review (ADR 0032 §4): `pending` → `in_review` (or
/// `rejected` by the automated checks) → `approved` or `rejected` by a reviewer → `published`
/// (NOT-480) → `pulled` (ADR 0032 §9's second level).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Uploaded, waiting for the automated checks.
    Pending,
    /// Checked, waiting for a reviewer.
    InReview,
    Rejected,
    /// A reviewer approved it; it waits to be countersigned and published.
    Approved,
    Published,
    /// Its developer or a reviewer took it down: its files aren't served and the catalog falls
    /// back to the version before it.
    Pulled,
}

impl State {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InReview => "in_review",
            Self::Rejected => "rejected",
            Self::Approved => "approved",
            Self::Published => "published",
            Self::Pulled => "pulled",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Pending,
            Self::InReview,
            Self::Rejected,
            Self::Approved,
            Self::Published,
            Self::Pulled,
        ]
        .into_iter()
        .find(|state| state.as_str() == text)
    }
}

/// A listing: the store page of one plugin id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// The plugin id it claims.
    pub id: String,
    /// The account that owns it.
    pub account_id: String,
    pub kind: Kind,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub categories: Vec<String>,
    pub homepage: Option<String>,
    pub source: Option<String>,
    pub support: Option<String>,
    /// `https://` URLs of the icon and the screenshots.
    pub icon: Option<String>,
    pub screenshots: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// An uploaded plugin package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingVersion {
    pub listing_id: String,
    pub version: String,
    pub state: State,
    /// `sha256:<hex>` of the package.
    pub sha256: String,
    pub size: i64,
    /// Where [`Blobs`] keeps it.
    pub blob: String,
    /// The key that signed it.
    pub developer: String,
    /// `notcho.json`, as uploaded.
    pub manifest: String,
    /// Who uploaded it.
    pub account_id: String,
    pub created_at: i64,
    /// The automated checks' report (JSON), once they ran.
    pub report: Option<String>,
    /// Why it was rejected; the developer sees it.
    pub reason: Option<String>,
}

/// An uploaded standalone app build of a version, for one OS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppBuild {
    pub listing_id: String,
    pub version: String,
    pub os: String,
    /// Its file name, as downloaded.
    pub file: String,
    pub state: State,
    pub sha256: String,
    pub size: i64,
    pub blob: String,
    pub created_at: i64,
    pub report: Option<String>,
    pub reason: Option<String>,
}

/// A listing's metadata, as its owner sends it. Every field is replaced.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ListingInput {
    pub kind: Kind,
    pub name: String,
    pub summary: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub categories: Vec<String>,
    pub homepage: Option<String>,
    pub source: Option<String>,
    pub support: Option<String>,
    pub icon: Option<String>,
    #[serde(default)]
    pub screenshots: Vec<String>,
}

/// A search: kind, category and page (from 1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Search {
    pub kind: Option<Kind>,
    pub category: Option<String>,
    pub page: Option<i64>,
}

/// Who publishes a listing, as its page shows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeveloperView {
    pub name: Option<String>,
    /// The domain the account verified: the badge.
    pub verified_domain: Option<String>,
}

/// What the developer and reviewers see of a version's or a build's review.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Review {
    pub reason: Option<String>,
    /// The automated checks' report: `rules` (their version), `checks` (each `name`, `outcome`
    /// `pass`, `warn` or `fail`, and `detail`) and, for a package that reads, `diff` (its
    /// permissions and hosts against the last approved version) and `code_diff` (its `index.js`
    /// against that version's, pretty-printed).
    pub report: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BuildView {
    pub os: String,
    pub file: String,
    pub state: State,
    pub sha256: String,
    pub size: i64,
    /// Where it downloads from, once published.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Only for the owner and reviewers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VersionView {
    pub version: String,
    pub state: State,
    pub sha256: String,
    pub size: i64,
    pub developer: String,
    /// `notcho.json`: permissions, engines and the app's platforms come from it.
    pub manifest: Value,
    pub created_at: i64,
    /// Where the package downloads from, once published: the countersigned package, whose
    /// `sha256` and `size` these are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub builds: Vec<BuildView>,
    /// Only for the owner and reviewers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListingView {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub categories: Vec<String>,
    pub homepage: Option<String>,
    pub source: Option<String>,
    pub support: Option<String>,
    pub icon: Option<String>,
    pub screenshots: Vec<String>,
    pub developer: DeveloperView,
    /// Published versions, newest first.
    pub versions: Vec<VersionView>,
}

/// A search result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListingSummary {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub summary: String,
    pub categories: Vec<String>,
    pub icon: Option<String>,
}

/// A listing on its developer's dashboard, with every version they uploaded.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OwnListing {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub versions: Vec<VersionView>,
}

/// Why a listing request failed; [`Error::code`] is the API's stable `code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Sign-in, scopes, input, not found, a dependency or the database.
    Account(accounts::Error),
    /// Another account's listing has the id.
    IdTaken,
    /// The id falls under this domain, which another account verified.
    IdReserved(String),
    /// The package breaks a rule of `notcho_core`, and which.
    InvalidPackage(String),
    /// The package's manifest is for another plugin id.
    WrongPlugin(String),
    Unsigned,
    /// No key the package's signature chain goes through is linked to the account.
    KeyNotLinked,
    /// The listing has this version or a later one.
    VersionNotNewer,
    /// The version has a build for that OS.
    BuildExists,
    /// Over the limit, in bytes.
    TooLarge(usize),
    /// A reviewer decided something that isn't in review.
    NotInReview,
    /// A build was approved before its version's package.
    VersionNotApproved,
    /// The update feed was refused, and why.
    InvalidFeed(String),
    /// A moderator delisted the listing.
    Delisted,
    /// That was done to the block already, or it was lifted.
    AlreadyDecided,
    /// Only a published version can be pulled.
    NotPublished,
}

impl Error {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Account(error) => error.code(),
            Self::IdTaken => "id_taken",
            Self::IdReserved(_) => "id_reserved",
            Self::InvalidPackage(_) => "invalid_package",
            Self::WrongPlugin(_) => "wrong_plugin",
            Self::Unsigned => "unsigned",
            Self::KeyNotLinked => "key_not_linked",
            Self::VersionNotNewer => "version_not_newer",
            Self::BuildExists => "build_exists",
            Self::TooLarge(_) => "too_large",
            Self::NotInReview => "not_in_review",
            Self::VersionNotApproved => "version_not_approved",
            Self::InvalidFeed(_) => "invalid_feed",
            Self::Delisted => "delisted",
            Self::AlreadyDecided => "already_decided",
            Self::NotPublished => "not_published",
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Account(error) => error.message(),
            Self::IdTaken => "another account's listing has that plugin id".to_owned(),
            Self::IdReserved(domain) => {
                format!("ids under {domain} belong to the account that verified it")
            }
            Self::InvalidPackage(why) => format!("the package was refused: {why}"),
            Self::WrongPlugin(id) => format!("the package is plugin {id}, not this listing's"),
            Self::Unsigned => "sign the package first (notcho keys, then notcho pack)".to_owned(),
            Self::KeyNotLinked => {
                "the package's signing key isn't linked to this account (notcho keys link)"
                    .to_owned()
            }
            Self::VersionNotNewer => {
                "the listing has this version or a later one; raise the version".to_owned()
            }
            Self::BuildExists => "this version has a build for that system".to_owned(),
            Self::TooLarge(most) => format!("the upload is over {most} bytes"),
            Self::NotInReview => {
                "only a version or build in review can be approved or rejected".to_owned()
            }
            Self::VersionNotApproved => {
                "approve the version's package before its builds".to_owned()
            }
            Self::InvalidFeed(why) => format!("the feed was refused: {why}"),
            Self::Delisted => "the listing was taken down; its takedowns say why".to_owned(),
            Self::AlreadyDecided => {
                "that was done to this block already, or it was lifted".to_owned()
            }
            Self::NotPublished => "only a published version can be pulled".to_owned(),
        }
    }
}

impl From<accounts::Error> for Error {
    fn from(error: accounts::Error) -> Self {
        Self::Account(error)
    }
}

impl From<StoreError> for Error {
    fn from(error: StoreError) -> Self {
        Self::Account(error.into())
    }
}

impl From<PortError> for Error {
    fn from(error: PortError) -> Self {
        Self::Account(error.into())
    }
}

type Result<T, E = Error> = std::result::Result<T, E>;

fn invalid(field: &'static str, why: &'static str) -> Error {
    Error::Account(accounts::Error::InvalidInput(field, why))
}

/// The ports the listing rules use.
pub struct ListingPorts {
    /// The community's store, for what the catalog shows of ratings and takedowns.
    pub store: Arc<dyn CommunityStore>,
    pub blobs: Arc<dyn Blobs>,
    pub scanner: Arc<dyn Scanner>,
    /// App builds' code signatures.
    pub signing: Arc<dyn CodeSigning>,
    /// The files the checks reject on sight, by `sha256:<hex>` ([`known_bad`]).
    pub known_bad: Vec<String>,
    /// Where reviewers are mailed of the blocks and appeals waiting for them, and the operator of
    /// a revoked subscription's renewal (`MARKET_REVIEWERS`); none mails no one.
    pub reviewers: Option<String>,
    pub clock: Arc<dyn Clock>,
    pub signer: Arc<dyn Signer>,
}

/// The listing rules. Publishing rights come from the account rules.
pub struct Listings {
    ports: ListingPorts,
    market: Arc<Marketplace>,
    /// The signed catalog's JSON, as last built: served as it is, without cloning or
    /// serialising it per request.
    catalog: Cache<axum::body::Bytes>,
    /// The blocks not lifted, as last read: every listing page and download asks for them.
    served: Cache<Vec<notcho_core::catalog::Block>>,
}

impl Listings {
    #[must_use]
    pub fn new(ports: ListingPorts, market: Arc<Marketplace>) -> Self {
        Self {
            ports,
            market,
            catalog: Cache::default(),
            served: Cache::default(),
        }
    }

    /// The account rules, to sign requests in.
    #[must_use]
    pub fn market(&self) -> &Arc<Marketplace> {
        &self.market
    }

    /// Where the reviewers (the operator) are mailed (`MARKET_REVIEWERS`).
    pub(crate) fn reviewers(&self) -> Option<&str> {
        self.ports.reviewers.as_deref()
    }

    async fn find(&self, id: &str) -> Result<Listing> {
        Ok(self
            .ports
            .store
            .listing(id)
            .await?
            .ok_or(accounts::Error::NotFound)?)
    }

    /// The listing `id`, if the request may publish it and its account owns it.
    async fn owned(&self, principal: &Principal, id: &str) -> Result<Listing> {
        self.market.may_publish(principal, id)?;
        let listing = self.find(id).await?;
        if listing.account_id == principal.account.id {
            Ok(listing)
        } else {
            Err(accounts::Error::Forbidden.into())
        }
    }
}
