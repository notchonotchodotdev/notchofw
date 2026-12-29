//! Ratings, reviews, reports and takedowns (ADR 0032 §9, §10; NOT-484). A signed-in account at
//! least 7 days old with a verified email rates a listing it doesn't own, 1 to 5 stars with an
//! optional review, once per listing (rating again replaces it; it can delete it), and the
//! listing's developer replies once to each review. Anyone signed in reports a listing, a version
//! or a review; reviewers work the reports' queue, take listings down (delist) and hide reviews,
//! each with a reason the developer sees, in an append-only log (a version is blocked through
//! `Listings::block`, whose signed record the revocation list reads). The public
//! reads add the rating to a listing's page, page its reviews and hide what was delisted.

use std::sync::Arc;

use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};

use crate::accounts::{self, Principal};
use crate::listings::{self, BlockView, ListingView, Listings, VersionView};
use crate::ports::{Clock, Random};
use crate::store::{StoreError, StoreResult};

pub mod store;

pub use store::{Action, Category, CommunityStore, Moderation, Rating, Report, ReportState};

/// Reviews per page.
pub const REVIEWS_PAGE: i64 = 20;
/// How old an account must be to rate (ADR 0032 §9).
pub const MIN_ACCOUNT_AGE: i64 = 7 * 86_400;
/// How long a decided report or a hidden review is kept, for appeals and investigations (§10).
pub const RETENTION: i64 = 365 * 86_400;
const MAX_TEXT_CHARS: usize = 2000;
const MAX_REASON_CHARS: usize = 1000;

/// Why a community request failed; [`Error::code`] is the API's stable `code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Sign-in, input, not found, the database, or a listing read.
    Listing(listings::Error),
    /// Rating needs an account at least 7 days old with a verified email.
    NotEligible,
    /// The review has the developer's reply.
    AlreadyReplied,
    /// The report was decided, or the takedown taken, before.
    AlreadyDecided,
}

impl Error {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Listing(error) => error.code(),
            Self::NotEligible => "not_eligible",
            Self::AlreadyReplied => "already_replied",
            Self::AlreadyDecided => "already_decided",
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Listing(error) => error.message(),
            Self::NotEligible => {
                "rating needs an account at least 7 days old with a verified email".to_owned()
            }
            Self::AlreadyReplied => "the developer replied to this review already".to_owned(),
            Self::AlreadyDecided => "a moderator did that already".to_owned(),
        }
    }
}

impl From<listings::Error> for Error {
    fn from(error: listings::Error) -> Self {
        Self::Listing(error)
    }
}

impl From<accounts::Error> for Error {
    fn from(error: accounts::Error) -> Self {
        Self::Listing(error.into())
    }
}

impl From<StoreError> for Error {
    fn from(error: StoreError) -> Self {
        Self::Listing(error.into())
    }
}

type Result<T, E = Error> = std::result::Result<T, E>;

/// Whether a moderator delisted listing `id`.
pub(crate) async fn delisted(store: &dyn CommunityStore, id: &str) -> StoreResult<bool> {
    let takedowns = store.takedowns(Some(id)).await?;
    Ok(takedowns.iter().any(|t| t.action == Action::Delist))
}

/// The average of `count` ratings whose stars add up to `sum`; none without ratings.
pub(crate) fn average(count: i64, sum: i64) -> Option<f64> {
    (count > 0).then_some(sum as f64 / count as f64)
}

fn invalid(field: &'static str, why: &'static str) -> Error {
    accounts::Error::InvalidInput(field, why).into()
}

/// `value` trimmed: at most `most` characters, and not empty if `required`.
fn text(
    value: &str,
    most: usize,
    required: bool,
    field: &'static str,
    why: &'static str,
) -> Result<String> {
    let trimmed = value.trim();
    if (required && trimmed.is_empty()) || trimmed.chars().count() > most {
        return Err(invalid(field, why));
    }
    Ok(trimmed.to_owned())
}

/// Refuses an API token: what accounts write in the community (and the takedowns their
/// developer reads) takes a session, so a `publish` token can't.
fn session(principal: &Principal) -> Result<()> {
    if principal.is_session() {
        Ok(())
    } else {
        Err(accounts::Error::Forbidden.into())
    }
}

fn reason(value: &str) -> Result<String> {
    text(
        value,
        MAX_REASON_CHARS,
        true,
        "reason",
        "give a reason of 1 to 1000 characters",
    )
}

/// A rating as its author sends it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RatingInput {
    pub stars: i32,
    #[serde(default)]
    pub text: String,
}

/// A report as the reporter sends it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReportInput {
    pub listing: String,
    pub version: Option<String>,
    pub review: Option<String>,
    pub category: Category,
    pub text: String,
}

/// A moderator's decision on a report.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReportDecision {
    /// Acted on (true), or nothing to act on (false).
    pub resolve: bool,
    pub reason: String,
    /// A fresh TOTP code: every moderator's action takes one.
    #[serde(default)]
    pub code: Option<String>,
}

/// A takedown: `delist` a listing or `hide` one of its reviews.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TakedownInput {
    pub action: Action,
    pub listing: String,
    pub review: Option<String>,
    pub reason: String,
    /// A fresh TOTP code: every moderator's action takes one.
    #[serde(default)]
    pub code: Option<String>,
}

/// A listing's rating: how many, and their average.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RatingSummary {
    pub count: i64,
    /// None until it has one.
    pub average: Option<f64>,
}

/// A listing's public page: [`ListingView`] and its rating.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListingPage {
    #[serde(flatten)]
    pub listing: ListingView,
    pub rating: RatingSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReplyView {
    pub text: String,
    pub at: i64,
}

/// A review as the listing's page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RatingView {
    pub id: String,
    /// The author's display name, if they set one.
    pub author: Option<String>,
    pub stars: i32,
    pub text: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub reply: Option<ReplyView>,
}

/// Who reported, so a moderator can reach them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reporter {
    pub account: String,
    pub email: Option<String>,
}

/// An open report as a moderator reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportView {
    pub id: String,
    pub listing: String,
    pub version: Option<String>,
    pub review: Option<String>,
    /// The reported review as it is now, unless its author deleted it.
    pub content: Option<RatingView>,
    pub category: Category,
    pub text: String,
    pub reporter: Reporter,
    pub created_at: i64,
}

/// What moderators took down of a listing, for its developer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Takedowns {
    /// Oldest first.
    pub takedowns: Vec<Moderation>,
    /// Oldest first, each with its history (confirmed, appealed, upheld, lifted).
    pub blocks: Vec<BlockView>,
}

/// The ports the community rules use.
pub struct CommunityPorts {
    pub store: Arc<dyn CommunityStore>,
    pub clock: Arc<dyn Clock>,
    pub random: Arc<dyn Random>,
}

/// The community rules. Sign-in and reviewer rights come from the account rules, listing pages
/// from the listing rules.
pub struct Community {
    ports: CommunityPorts,
    listings: Arc<Listings>,
}

impl Community {
    #[must_use]
    pub fn new(ports: CommunityPorts, listings: Arc<Listings>) -> Self {
        Self { ports, listings }
    }

    /// The listing rules, for the routes that don't involve the community.
    #[must_use]
    pub fn listings(&self) -> &Arc<Listings> {
        &self.listings
    }

    fn now(&self) -> i64 {
        self.ports.clock.now()
    }

    fn id(&self) -> String {
        HEXLOWER.encode(&self.ports.random.bytes(16))
    }

    async fn find(&self, id: &str) -> Result<listings::Listing> {
        Ok(self
            .ports
            .store
            .listing(id)
            .await?
            .ok_or(accounts::Error::NotFound)?)
    }

    /// Listing `id`, unless it was delisted.
    async fn listed(&self, id: &str) -> Result<listings::Listing> {
        let listing = self.find(id).await?;
        if delisted(self.ports.store.as_ref(), id).await? {
            return Err(accounts::Error::NotFound.into());
        }
        Ok(listing)
    }

    /// Review `review` of listing `id`.
    async fn find_review(&self, id: &str, review: &str) -> Result<Rating> {
        let rating = self.ports.store.rating(review).await?;
        Ok(rating
            .filter(|r| r.listing_id == id)
            .ok_or(accounts::Error::NotFound)?)
    }

    async fn view(&self, rating: Rating) -> Result<RatingView> {
        let author = self.ports.store.account(&rating.account_id).await?;
        Ok(RatingView {
            id: rating.id,
            author: author.and_then(|a| a.display_name),
            stars: rating.stars,
            text: rating.text,
            created_at: rating.created_at,
            updated_at: rating.updated_at,
            reply: rating
                .reply
                .zip(rating.replied_at)
                .map(|(text, at)| ReplyView { text, at }),
        })
    }

    // The public reads.

    /// Listing `id`'s page with its rating, unless it was delisted.
    pub async fn listing(&self, id: &str) -> Result<ListingPage> {
        self.listed(id).await?;
        let listing = self.listings.listing(id).await?;
        let (count, sum) = self.ports.store.rating_totals(id).await?;
        Ok(ListingPage {
            listing,
            rating: RatingSummary {
                count,
                average: average(count, sum),
            },
        })
    }

    /// One version of listing `id`, unless the listing was delisted.
    pub async fn version(&self, id: &str, version: &str) -> Result<VersionView> {
        self.listed(id).await?;
        Ok(self.listings.version(id, version).await?)
    }

    /// Listing `id`'s reviews that aren't hidden, newest first, [`REVIEWS_PAGE`] a page.
    pub async fn reviews(&self, id: &str, page: Option<i64>) -> Result<Vec<RatingView>> {
        let page = page.unwrap_or(1);
        if page < 1 {
            return Err(invalid("page", "pages start at 1"));
        }
        self.listed(id).await?;
        let offset = (page - 1).saturating_mul(REVIEWS_PAGE);
        let ratings = self.ports.store.ratings(id, offset, REVIEWS_PAGE).await?;
        let mut views = Vec::with_capacity(ratings.len());
        for rating in ratings {
            views.push(self.view(rating).await?);
        }
        Ok(views)
    }

    // What signed-in accounts do.

    /// Rates listing `id` for the request's account, or replaces its rating.
    pub async fn rate(
        &self,
        principal: &Principal,
        id: &str,
        input: &RatingInput,
    ) -> Result<RatingView> {
        session(principal)?;
        let listing = self.listed(id).await?;
        let account = &principal.account;
        if listing.account_id == account.id {
            return Err(accounts::Error::Forbidden.into());
        }
        let now = self.now();
        if account.email.is_none() || now - account.created_at < MIN_ACCOUNT_AGE {
            return Err(Error::NotEligible);
        }
        if !(1..=5).contains(&input.stars) {
            return Err(invalid("stars", "rate from 1 to 5 stars"));
        }
        let text = text(
            &input.text,
            MAX_TEXT_CHARS,
            false,
            "text",
            "a review has at most 2000 characters",
        )?;
        let rating = Rating {
            id: self.id(),
            listing_id: id.to_owned(),
            account_id: account.id.clone(),
            stars: input.stars,
            text,
            reply: None,
            replied_at: None,
            hidden_at: None,
            created_at: now,
            updated_at: now,
        };
        let stored = self.ports.store.put_rating(&rating).await?;
        self.view(stored).await
    }

    /// Deletes the request's account's review `review` of listing `id`.
    pub async fn delete_review(&self, principal: &Principal, id: &str, review: &str) -> Result<()> {
        session(principal)?;
        let rating = self.find_review(id, review).await?;
        if rating.account_id != principal.account.id {
            return Err(accounts::Error::Forbidden.into());
        }
        Ok(self
            .ports
            .store
            .delete_rating(review, &principal.account.id)
            .await?)
    }

    /// The developer's reply to review `review` of their listing `id`; once per review.
    pub async fn reply(
        &self,
        principal: &Principal,
        id: &str,
        review: &str,
        reply: &str,
    ) -> Result<RatingView> {
        session(principal)?;
        let listing = self.find(id).await?;
        if listing.account_id != principal.account.id {
            return Err(accounts::Error::Forbidden.into());
        }
        let mut rating = self.find_review(id, review).await?;
        if rating.hidden_at.is_some() {
            return Err(accounts::Error::NotFound.into());
        }
        let reply = text(
            reply,
            MAX_TEXT_CHARS,
            true,
            "text",
            "reply with 1 to 2000 characters",
        )?;
        let now = self.now();
        if !self.ports.store.reply(review, &reply, now).await? {
            return Err(Error::AlreadyReplied);
        }
        rating.reply = Some(reply);
        rating.replied_at = Some(now);
        self.view(rating).await
    }

    /// Reports a listing, one of its versions or one of its reviews; the report's id. Each
    /// account's reports are rate-limited.
    pub async fn report(&self, principal: &Principal, input: &ReportInput) -> Result<String> {
        session(principal)?;
        self.listings.market().count_report(principal).await?;
        let id = &input.listing;
        self.find(id).await?;
        if let Some(version) = &input.version {
            let found = self.ports.store.version(id, version).await?;
            found.ok_or(accounts::Error::NotFound)?;
        }
        if let Some(review) = &input.review {
            self.find_review(id, review).await?;
        }
        let text = text(
            &input.text,
            MAX_TEXT_CHARS,
            true,
            "text",
            "say what is wrong in 1 to 2000 characters",
        )?;
        let report = Report {
            id: self.id(),
            account_id: principal.account.id.clone(),
            listing_id: id.clone(),
            version: input.version.clone(),
            review_id: input.review.clone(),
            category: input.category,
            text,
            state: ReportState::Open,
            created_at: self.now(),
            decided_at: None,
        };
        self.ports.store.insert_report(&report).await?;
        Ok(report.id)
    }

    /// The takedowns and version blocks of listing `id`, with their reasons, for its developer.
    pub async fn takedowns(&self, principal: &Principal, id: &str) -> Result<Takedowns> {
        session(principal)?;
        let listing = self.find(id).await?;
        if listing.account_id != principal.account.id {
            return Err(accounts::Error::Forbidden.into());
        }
        let takedowns = self.ports.store.takedowns(Some(id)).await?;
        let blocks = self.listings.blocks_of(Some(id)).await?;
        Ok(Takedowns { takedowns, blocks })
    }

    // What moderators (reviewers) do.

    /// The open reports, oldest first.
    pub async fn reports(&self, principal: &Principal) -> Result<Vec<ReportView>> {
        self.listings.market().may_review(principal)?;
        let reports = self.ports.store.open_reports().await?;
        let mut views = Vec::with_capacity(reports.len());
        for report in reports {
            let content = match &report.review_id {
                Some(review) => match self.ports.store.rating(review).await? {
                    Some(rating) => Some(self.view(rating).await?),
                    None => None,
                },
                None => None,
            };
            let reporter = self.ports.store.account(&report.account_id).await?;
            views.push(ReportView {
                id: report.id,
                listing: report.listing_id,
                version: report.version,
                review: report.review_id,
                content,
                category: report.category,
                text: report.text,
                reporter: Reporter {
                    account: report.account_id,
                    email: reporter.and_then(|a| a.email),
                },
                created_at: report.created_at,
            });
        }
        Ok(views)
    }

    /// Refuses a moderator acting on a listing of their own account, as in review.
    async fn not_own(&self, principal: &Principal, id: &str) -> Result<()> {
        let listing = self.ports.store.listing(id).await?;
        if listing.is_some_and(|l| l.account_id == principal.account.id) {
            return Err(accounts::Error::Forbidden.into());
        }
        Ok(())
    }

    /// Resolves or dismisses open report `id`, with a reason, in the moderation log.
    pub async fn decide_report(
        &self,
        principal: &Principal,
        id: &str,
        decision: &ReportDecision,
    ) -> Result<()> {
        self.listings.market().may_review(principal)?;
        let report = self
            .ports
            .store
            .report(id)
            .await?
            .ok_or(accounts::Error::NotFound)?;
        self.not_own(principal, &report.listing_id).await?;
        let entry = Moderation {
            action: if decision.resolve {
                Action::Resolve
            } else {
                Action::Dismiss
            },
            listing_id: report.listing_id,
            version: report.version,
            review_id: report.review_id,
            report_id: Some(report.id),
            actor: principal.account.id.clone(),
            reason: reason(&decision.reason)?,
            at: self.now(),
        };
        let market = self.listings.market();
        market
            .may_moderate(principal, decision.code.as_deref())
            .await?;
        if !self.ports.store.moderate(&entry).await? {
            return Err(Error::AlreadyDecided);
        }
        Ok(())
    }

    /// Delists a listing or hides one of its reviews, with a reason
    /// the developer sees, in the moderation log.
    pub async fn take_down(
        &self,
        principal: &Principal,
        input: &TakedownInput,
    ) -> Result<Moderation> {
        self.listings.market().may_review(principal)?;
        self.not_own(principal, &input.listing).await?;
        let id = &input.listing;
        self.find(id).await?;
        let reason = reason(&input.reason)?;
        let review = match input.action {
            Action::Delist => None,
            Action::Hide => {
                let review = input
                    .review
                    .as_deref()
                    .ok_or_else(|| invalid("review", "name the review to hide"))?;
                self.find_review(id, review).await?;
                Some(review.to_owned())
            }
            Action::Resolve | Action::Dismiss => {
                return Err(invalid("action", "take down with delist or hide"));
            }
        };
        let entry = Moderation {
            action: input.action,
            listing_id: id.clone(),
            version: None,
            review_id: review,
            report_id: None,
            actor: principal.account.id.clone(),
            reason,
            at: self.now(),
        };
        let market = self.listings.market();
        market
            .may_moderate(principal, input.code.as_deref())
            .await?;
        if !self.ports.store.moderate(&entry).await? {
            return Err(Error::AlreadyDecided);
        }
        Ok(entry)
    }

    /// Deletes the reports decided, and the reviews hidden, over [`RETENTION`] ago; how many.
    /// The service runs it hourly. The moderation log keeps each decision and its reason.
    pub async fn clean_up(&self) -> Result<u64> {
        Ok(self
            .ports
            .store
            .delete_closed(self.now() - RETENTION)
            .await?)
    }
}
