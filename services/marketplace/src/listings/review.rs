//! The human review queue (ADR 0032 §4, step 3; NOT-479). Reviewers are accounts an admin flags
//! in the database (`accounts.reviewer`); they act from a session with TOTP on. A reviewer lists
//! what waits for them, oldest first, reads a version's report, builds and log, and approves or
//! rejects it, or one of its builds, with a reason the developer sees. Each decision is a row in
//! the append-only review log. Approved versions wait to be countersigned and published (NOT-480).
//! The developer sees each of their versions' states, reasons and reports, and is mailed each
//! decision, a reviewer's or the checks' rejection (NOT-532).

use serde::Deserialize;

use super::*;

const MAX_REASON_CHARS: usize = 1000;

/// A reviewer's decision. Rejecting needs a reason; approving may carry a note.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Decision {
    pub approve: bool,
    #[serde(default)]
    pub reason: Option<String>,
    /// A fresh TOTP code: every reviewer's action takes one.
    #[serde(default)]
    pub code: Option<String>,
}

/// A version (or, with `os`, one of its builds) waiting for a reviewer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueItem {
    pub listing: String,
    pub version: String,
    pub os: Option<String>,
    pub uploaded_at: i64,
}

/// What a reviewer reads of a version.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReviewView {
    pub listing: String,
    /// The account that owns the listing.
    pub owner: String,
    /// The version with its report, and every build with its own.
    pub version: VersionView,
    /// Each move of the version and its builds, oldest first.
    pub log: Vec<Move>,
}

impl Listings {
    /// What waits for a reviewer: versions and builds in review, oldest first.
    pub async fn queue(&self, principal: &Principal) -> Result<Vec<QueueItem>> {
        self.market.may_review(principal)?;
        let versions = self.ports.store.versions_in(State::InReview).await?;
        let builds = self.ports.store.builds_in(State::InReview).await?;
        let mut queue: Vec<QueueItem> = versions
            .into_iter()
            .map(|v| QueueItem {
                listing: v.listing_id,
                version: v.version,
                os: None,
                uploaded_at: v.created_at,
            })
            .chain(builds.into_iter().map(|b| QueueItem {
                listing: b.listing_id,
                version: b.version,
                os: Some(b.os),
                uploaded_at: b.created_at,
            }))
            .collect();
        queue.sort_by_key(|item| item.uploaded_at);
        Ok(queue)
    }

    /// Version `version` of listing `id` as a reviewer reads it.
    pub async fn review(
        &self,
        principal: &Principal,
        id: &str,
        version: &str,
    ) -> Result<ReviewView> {
        let listing = self.reviewable(principal, id).await?;
        let view = self.version_of(id, version, true).await?;
        let log = self.ports.store.log(id, version).await?;
        Ok(ReviewView {
            listing: listing.id,
            owner: listing.account_id,
            version: view,
            log,
        })
    }

    /// Approves or rejects version `version` of listing `id` in review, or its build for `os`. A
    /// build is approved only once its version is. Answers the version as a reviewer reads it.
    pub async fn decide(
        &self,
        principal: &Principal,
        id: &str,
        version: &str,
        os: Option<&str>,
        decision: &Decision,
    ) -> Result<VersionView> {
        let listing = self.reviewable(principal, id).await?;
        let found = self
            .ports
            .store
            .version(id, version)
            .await?
            .ok_or(accounts::Error::NotFound)?;
        let state = match os {
            None => found.state,
            Some(os) => {
                let builds = self.ports.store.builds(id).await?;
                let build = builds
                    .into_iter()
                    .find(|b| b.version == version && b.os == os)
                    .ok_or(accounts::Error::NotFound)?;
                let ready = matches!(found.state, State::Approved | State::Published);
                if decision.approve && !ready {
                    return Err(Error::VersionNotApproved);
                }
                build.state
            }
        };
        if state != State::InReview {
            return Err(Error::NotInReview);
        }
        let change = Move {
            listing_id: id.to_owned(),
            version: version.to_owned(),
            os: os.map(str::to_owned),
            from: State::InReview,
            to: if decision.approve {
                State::Approved
            } else {
                State::Rejected
            },
            actor: principal.account.id.clone(),
            reason: reason(decision)?,
            at: self.ports.clock.now(),
        };
        self.market
            .may_moderate(principal, decision.code.as_deref())
            .await?;
        // Read before the change, so a failure here doesn't hide one already made.
        let owner = self.ports.store.account(&listing.account_id).await?;
        if !self.ports.store.transition(&change, None).await? {
            return Err(accounts::Error::Conflict.into());
        }
        self.notify(owner.and_then(|a| a.email).as_deref(), &change)
            .await;
        self.version_of(id, version, true).await
    }

    /// The email of listing `id`'s owner, if their account has one.
    pub(super) async fn owner_email(&self, id: &str) -> Result<Option<String>> {
        let listing = self.find(id).await?;
        let owner = self.ports.store.account(&listing.account_id).await?;
        Ok(owner.and_then(|a| a.email))
    }

    /// Mails the listing's owner, at `to`, the decision `change` made.
    pub(super) async fn notify(&self, to: Option<&str>, change: &Move) {
        let (id, version) = (&change.listing_id, &change.version);
        let what = match &change.os {
            None => format!("{id} {version}"),
            Some(os) => format!("the {os} build of {id} {version}"),
        };
        let approved = change.to == State::Approved;
        let who = match change.actor.as_str() {
            CHECKS_ACTOR => "The automated checks",
            SIGNER_ACTOR => "The publishing step",
            _ => "A reviewer",
        };
        let decided = if approved { "approved" } else { "rejected" };
        let then = if approved {
            "; it will be published shortly."
        } else {
            "."
        };
        let mut body = format!("{who} {decided} {what} on the notcho marketplace{then}");
        if let Some(reason) = &change.reason {
            let label = if approved { "Their note" } else { "Why" };
            body.push_str(&format!("\n\n{label}: {reason}"));
        }
        let subject = format!("{what} was {decided}");
        self.market.notify(to, &subject, &body).await;
    }

    /// Every version of listing `id` the request's account uploaded, newest first, with its
    /// state, reason and report, and its builds with theirs.
    pub async fn uploads(&self, principal: &Principal, id: &str) -> Result<Vec<VersionView>> {
        self.owned(principal, id).await?;
        let versions = self.ports.store.versions(id).await?;
        let builds = self.ports.store.builds(id).await?;
        Ok(self.newest_first(versions, &builds, |_| true, true))
    }

    /// The listings of a session's account, by name, each with every version as [`Self::uploads`]
    /// shows it: the website's dashboard.
    pub async fn mine(&self, principal: &Principal) -> Result<Vec<OwnListing>> {
        if !principal.is_session() {
            return Err(accounts::Error::Forbidden.into());
        }
        let mut own = Vec::new();
        for listing in self.ports.store.listings_of(&principal.account.id).await? {
            let versions = self.ports.store.versions(&listing.id).await?;
            let builds = self.ports.store.builds(&listing.id).await?;
            own.push(OwnListing {
                versions: self.newest_first(versions, &builds, |_| true, true),
                id: listing.id,
                name: listing.name,
                kind: listing.kind,
            });
        }
        Ok(own)
    }

    /// Listing `id`, if the request may review it: a reviewer's, not of their own account.
    pub(super) async fn reviewable(&self, principal: &Principal, id: &str) -> Result<Listing> {
        self.market.may_review(principal)?;
        let listing = self.find(id).await?;
        if listing.account_id == principal.account.id {
            return Err(accounts::Error::Forbidden.into());
        }
        Ok(listing)
    }
}

/// The decision's reason, trimmed: needed to reject, at most 1000 characters.
fn reason(decision: &Decision) -> Result<Option<String>> {
    let text = decision
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let fits = text.is_none_or(|t| t.chars().count() <= MAX_REASON_CHARS);
    if !fits || (text.is_none() && !decision.approve) {
        return Err(invalid(
            "reason",
            "give a reason of up to 1000 characters; a rejection needs one",
        ));
    }
    Ok(text.map(str::to_owned))
}
