//! The `CommunityStore` port: ratings and reviews, reports and the moderation log, beside the
//! listing data. The Postgres store and the tests' in-memory fake pass the same contract
//! (`tests/support/community_contract.rs`).

use serde::{Deserialize, Serialize};

use crate::listings::ListingStore;
use crate::ports::BoxFuture;
use crate::store::StoreResult;

/// An account's rating of a listing, with its review text and the developer's reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rating {
    pub id: String,
    pub listing_id: String,
    pub account_id: String,
    /// 1 to 5.
    pub stars: i32,
    /// The review; empty for a rating alone.
    pub text: String,
    pub reply: Option<String>,
    pub replied_at: Option<i64>,
    /// When a reviewer hid it: it leaves the listing's page and its rating.
    pub hidden_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// What a report is about (ADR 0032 §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    /// Malware or a security problem.
    Malware,
    /// Impersonation or a trademark.
    Impersonation,
    /// A copyright notice (DMCA-style).
    Copyright,
    Spam,
    Privacy,
    Other,
}

impl Category {
    pub const ALL: [Self; 6] = [
        Self::Malware,
        Self::Impersonation,
        Self::Copyright,
        Self::Spam,
        Self::Privacy,
        Self::Other,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Malware => "malware",
            Self::Impersonation => "impersonation",
            Self::Copyright => "copyright",
            Self::Spam => "spam",
            Self::Privacy => "privacy",
            Self::Other => "other",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == text)
    }
}

/// Where a report is: open in the moderation queue, or decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReportState {
    Open,
    /// A moderator acted on it.
    Resolved,
    /// A moderator found nothing to act on.
    Dismissed,
}

impl ReportState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Resolved => "resolved",
            Self::Dismissed => "dismissed",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Open, Self::Resolved, Self::Dismissed]
            .into_iter()
            .find(|s| s.as_str() == text)
    }
}

/// A report of a listing, one of its versions or one of its reviews.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub id: String,
    /// Who reported it: their account is the contact.
    pub account_id: String,
    pub listing_id: String,
    pub version: Option<String>,
    pub review_id: Option<String>,
    pub category: Category,
    pub text: String,
    pub state: ReportState,
    pub created_at: i64,
    pub decided_at: Option<i64>,
}

/// A moderator's action: a takedown (`delist`, `hide`, `block`) or a report's decision
/// (`resolve`, `dismiss`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// The listing leaves search and the public reads; it is kept for the record.
    Delist,
    /// A review leaves the listing's page and its rating.
    Hide,
    /// A version is blocked: the signed revocation list (NOT-480's lane) reads these.
    Block,
    Resolve,
    Dismiss,
}

impl Action {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Delist => "delist",
            Self::Hide => "hide",
            Self::Block => "block",
            Self::Resolve => "resolve",
            Self::Dismiss => "dismiss",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Delist,
            Self::Hide,
            Self::Block,
            Self::Resolve,
            Self::Dismiss,
        ]
        .into_iter()
        .find(|a| a.as_str() == text)
    }

    /// Whether it takes something down, rather than deciding a report.
    #[must_use]
    pub fn is_takedown(self) -> bool {
        matches!(self, Self::Delist | Self::Hide | Self::Block)
    }
}

/// A row of the append-only moderation log: who did what to which listing, version, review or
/// report, and why. The takedowns among them are the record a developer and the revocation list
/// read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Moderation {
    pub action: Action,
    #[serde(rename = "listing")]
    pub listing_id: String,
    pub version: Option<String>,
    #[serde(rename = "review")]
    pub review_id: Option<String>,
    #[serde(skip)]
    pub report_id: Option<String>,
    /// The moderator's account id; staff stay unnamed to the developer.
    #[serde(skip)]
    pub actor: String,
    /// The statement of reasons the developer sees.
    pub reason: String,
    pub at: i64,
}

/// Ratings, reports and the moderation log.
pub trait CommunityStore: ListingStore {
    /// Inserts `rating`, or, when its account rated the listing before, replaces that rating's
    /// stars, text and `updated_at`; returns the rating as stored.
    fn put_rating<'a>(&'a self, rating: &'a Rating) -> BoxFuture<'a, StoreResult<Rating>>;
    fn rating<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Rating>>>;
    /// The listing's ratings that aren't hidden, newest first (then by id).
    fn ratings<'a>(
        &'a self,
        listing: &'a str,
        offset: i64,
        limit: i64,
    ) -> BoxFuture<'a, StoreResult<Vec<Rating>>>;
    /// How many ratings of the listing aren't hidden, and their stars' sum.
    fn rating_totals<'a>(&'a self, listing: &'a str) -> BoxFuture<'a, StoreResult<(i64, i64)>>;
    /// Deletes rating `id` if `account` made it.
    fn delete_rating<'a>(&'a self, id: &'a str, account: &'a str)
    -> BoxFuture<'a, StoreResult<()>>;
    /// Sets the developer's reply to rating `id` unless it has one; whether it did.
    fn reply<'a>(&'a self, id: &'a str, text: &'a str, at: i64)
    -> BoxFuture<'a, StoreResult<bool>>;

    fn insert_report<'a>(&'a self, report: &'a Report) -> BoxFuture<'a, StoreResult<()>>;
    fn report<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoreResult<Option<Report>>>;
    /// The open reports, oldest first (then by id): the moderation queue.
    fn open_reports(&self) -> BoxFuture<'_, StoreResult<Vec<Report>>>;

    /// Takes `action` and appends it to the log, at once, if it still applies: the listing isn't
    /// delisted yet (`delist`), the version isn't blocked yet (`block`), the review isn't hidden
    /// yet (`hide`, which sets its `hidden_at`), the report is still open (`resolve`, `dismiss`,
    /// which set its state and `decided_at`). Whether it did, so of two moderators, one wins.
    fn moderate<'a>(&'a self, action: &'a Moderation) -> BoxFuture<'a, StoreResult<bool>>;
    /// The takedowns (`delist`, `hide`, `block`) of `listing`, or of every listing, oldest first.
    fn takedowns<'a>(
        &'a self,
        listing: Option<&'a str>,
    ) -> BoxFuture<'a, StoreResult<Vec<Moderation>>>;

    /// Deletes the reports decided, and the ratings hidden, at or before `before`; how many.
    fn delete_closed(&self, before: i64) -> BoxFuture<'_, StoreResult<u64>>;
}
