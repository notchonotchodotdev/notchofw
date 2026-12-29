//! What follows a block, and pulling a version (ADR 0032 §9's process and second level;
//! NOT-534). A block is served the moment a reviewer makes it, as the ADR's emergency path: a
//! second reviewer confirms it, and reviewers see the blocks waiting for one
//! ([`Listings::open_blocks`]). The developer appeals a block once; a reviewer other than the
//! one who blocked answers the appeal, upholding or lifting it. Any reviewer may lift a block that
//! no appeal waits on. Each step is a row of the block's append-only history, taken once, and
//! mailed: the developer of each reviewer's step, the reviewers of a new block and an appeal. A
//! block no second reviewer confirmed within a day is overdue. A lifted block leaves the
//! revocation list and the catalog, and an unblock tells hosts that kept it. A pulled version
//! (its developer's or a reviewer's choice) leaves the catalog, which falls back to the version
//! before it, and its files aren't served.

use notcho_core::catalog::{Block, Unblock};

use super::store::{BlockAction, BlockEvent, VersionBlock};
use super::*;

const MAX_REASON_CHARS: usize = 1000;
/// How long a block made by one reviewer waits for a second (ADR 0032 §9), in seconds.
const CONFIRM_WITHIN: i64 = 86_400;

/// A block with its history, as its developer and reviewers see it: without who acted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockView {
    pub id: i64,
    /// The signed block: `plugin`, `versions`, `reason` and `signature`.
    #[serde(flatten)]
    pub block: Block,
    pub at: i64,
    /// Oldest first.
    pub events: Vec<BlockEvent>,
    /// Neither confirmed nor lifted a day after it was made, by `now`.
    pub overdue: bool,
}

impl BlockView {
    pub(super) fn of(kept: VersionBlock, events: Vec<BlockEvent>, now: i64) -> Self {
        let mut view = Self {
            id: kept.id,
            block: kept.block,
            at: kept.at,
            events,
            overdue: false,
        };
        view.overdue = now - view.at >= CONFIRM_WITHIN
            && !view.has(BlockAction::Confirm)
            && !view.has(BlockAction::Lift);
        view
    }

    /// The block's plugin and versions, for mail.
    fn what(&self) -> String {
        format!("{} {}", self.block.plugin, self.block.versions)
    }

    fn has(&self, action: BlockAction) -> bool {
        self.events.iter().any(|e| e.action == action)
    }

    /// Whether an appeal waits for a reviewer's answer.
    fn appeal_waits(&self) -> bool {
        self.has(BlockAction::Appeal) && !self.has(BlockAction::Uphold)
    }
}

/// Why a version is pulled.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PullInput {
    pub reason: String,
    /// A fresh TOTP code: a reviewer's pull of another account's version takes one.
    #[serde(default)]
    pub code: Option<String>,
}

/// `text` trimmed, 1 to 1000 characters.
fn reason(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_REASON_CHARS {
        return Err(invalid("reason", "give a reason of 1 to 1000 characters"));
    }
    Ok(text.to_owned())
}

impl Listings {
    /// The blocks of listing `listing` (or of every listing), oldest first, each with who blocked
    /// it and its history.
    async fn histories(&self, listing: Option<&str>) -> Result<Vec<(String, BlockView)>> {
        let blocks = self.ports.store.blocks().await?;
        let events = self.ports.store.block_events().await?;
        let now = self.ports.clock.now();
        Ok(blocks
            .into_iter()
            .filter(|b| listing.is_none_or(|id| b.block.plugin == id))
            .map(|b| {
                let mine = events.iter().filter(|e| e.block == b.id).cloned().collect();
                (b.actor.clone(), BlockView::of(b, mine, now))
            })
            .collect())
    }

    /// The blocks of listing `listing` (or of every listing), oldest first, with their histories.
    pub async fn blocks_of(&self, listing: Option<&str>) -> Result<Vec<BlockView>> {
        let histories = self.histories(listing).await?;
        Ok(histories.into_iter().map(|(_, view)| view).collect())
    }

    /// The blocks hosts are told of: every block not lifted, oldest first. Kept like the catalog
    /// until the store's generation moves, which a block and each step of its history move.
    pub(super) async fn served_blocks(&self) -> Result<Vec<Block>> {
        let generation = self.generation().await?;
        let now = self.ports.clock.now();
        if let Some(kept) = self.served.get(generation, now) {
            return Ok(kept);
        }
        let views = self.blocks_of(None).await?;
        let served: Vec<Block> = (views.into_iter())
            .filter(|b| !b.has(BlockAction::Lift))
            .map(|b| b.block)
            .collect();
        self.served.put(generation, now, served.clone());
        Ok(served)
    }

    /// Whether a block not lifted takes version `version` of listing `id`.
    pub(super) async fn blocked(&self, id: &str, version: &str) -> Result<bool> {
        let blocks = self.served_blocks().await?;
        Ok(blocks.iter().any(|b| b.covers(id, version)))
    }

    /// The revocation list's blocks and unblocks, oldest first: every block not lifted, and the
    /// unblock its lift stored of each lifted one. Reminds the reviewers, once, of each overdue
    /// block: hosts fetch the list, which is built again once it changed or is an hour old, so the
    /// reminder needs no scheduler. Not kept here: its one caller, through
    /// [`Listings::revocations`], is `Payments::revocations`, which keeps the whole list it built by
    /// the store's generation (NOT-552).
    pub(super) async fn block_entries(&self) -> Result<(Vec<Block>, Vec<Unblock>)> {
        let (mut blocks, mut unblocks) = (Vec::new(), Vec::new());
        for view in self.blocks_of(None).await? {
            if view.overdue && self.ports.store.remind(view.id).await? {
                let what = view.what();
                let body = format!(
                    "A reviewer blocked {what} a day ago, and no second reviewer has confirmed or \
                     lifted it yet.\n\nWhy: {}",
                    view.block.reason
                );
                let subject = format!("The block of {what} is overdue");
                let reviewers = self.ports.reviewers.as_deref();
                self.market.notify(reviewers, &subject, &body).await;
            }
            match view.events.iter().find(|e| e.action == BlockAction::Lift) {
                None => blocks.push(view.block),
                // A lift stored before its unblock was (migration 0018) has none to serve.
                Some(lift) => unblocks.extend(lift.unblock.clone().map(|signature| Unblock {
                    plugin: view.block.plugin.clone(),
                    block: view.block.signature.clone(),
                    signature,
                })),
            }
        }
        Ok((blocks, unblocks))
    }

    /// What waits for a reviewer, oldest first: the blocks not lifted that no second reviewer
    /// confirmed, or whose appeal waits for an answer.
    pub async fn open_blocks(&self, principal: &Principal) -> Result<Vec<BlockView>> {
        self.market.may_review(principal)?;
        let views = self.blocks_of(None).await?;
        Ok(views
            .into_iter()
            .filter(|b| !b.has(BlockAction::Lift))
            .filter(|b| !b.has(BlockAction::Confirm) || b.appeal_waits())
            .collect())
    }

    /// Takes `action` on block `block` of listing `id`, for `why`: the listing's developer
    /// appeals; a reviewer confirms, upholds or lifts. Each is taken once, and nothing follows a
    /// lift. Confirming and answering an appeal take a reviewer other than the one who blocked,
    /// and a reviewer's step a fresh TOTP `code`. Answers the block as it is then.
    pub async fn act_on_block(
        &self,
        principal: &Principal,
        id: &str,
        block: i64,
        action: BlockAction,
        why: &str,
        code: Option<&str>,
    ) -> Result<BlockView> {
        let histories = self.histories(Some(id)).await?;
        let (blocker, mut view) = (histories.into_iter())
            .find(|(_, b)| b.id == block)
            .ok_or(accounts::Error::NotFound)?;
        let by_blocker = blocker == principal.account.id;
        if action == BlockAction::Appeal {
            self.owned(principal, id).await?;
        } else {
            self.reviewable(principal, id).await?;
            let second = match action {
                BlockAction::Confirm | BlockAction::Uphold => true,
                _ => view.appeal_waits(),
            };
            if second && by_blocker {
                return Err(accounts::Error::Forbidden.into());
            }
            if action == BlockAction::Uphold && !view.has(BlockAction::Appeal) {
                return Err(invalid("action", "uphold answers an appeal; there is none"));
            }
        }
        let why = reason(why)?;
        if action != BlockAction::Appeal {
            self.market.may_moderate(principal, code).await?;
        }
        let event = BlockEvent {
            block,
            action,
            actor: principal.account.id.clone(),
            reason: why,
            at: self.ports.clock.now(),
            // Signed once, as the block is lifted: the revocation list serves it as kept.
            unblock: match action {
                BlockAction::Lift => Some(self.ports.signer.unblock(&view.block).await?.signature),
                _ => None,
            },
        };
        // Read before the step, so a failure here doesn't hide one already taken.
        let owner = self.owner_email(id).await?;
        if view.has(BlockAction::Lift) || !self.ports.store.block_event(&event).await? {
            return Err(Error::AlreadyDecided);
        }
        let what = view.what();
        let why = &event.reason;
        if action == BlockAction::Appeal {
            let subject = format!("An appeal of the block of {what} waits");
            let body = format!(
                "The developer appealed the block of {what}: a reviewer other than the one who \
                 blocked it upholds or lifts it.\n\nWhy: {why}"
            );
            let reviewers = self.ports.reviewers.as_deref();
            self.market.notify(reviewers, &subject, &body).await;
        } else {
            let done = match action {
                BlockAction::Confirm => "confirmed",
                BlockAction::Uphold => "upheld",
                _ => "lifted",
            };
            let subject = format!("The block of {what} was {done}");
            let body = format!(
                "A reviewer {done} the block of {what} on the notcho marketplace.\n\nWhy: {why}"
            );
            self.market.notify(owner.as_deref(), &subject, &body).await;
        }
        view.events.push(event);
        Ok(view)
    }

    /// Mails the listing's developer, at `owner`, and the reviewers that block `view` was made.
    pub(super) async fn mail_block(&self, owner: Option<&str>, view: &BlockView) {
        let (what, why) = (view.what(), &view.block.reason);
        let body = format!(
            "A reviewer blocked {what} on the notcho marketplace: hosts disable it and don't \
             install it. A second reviewer confirms the block, and you may appeal it once.\n\n\
             Why: {why}"
        );
        let subject = format!("{what} was blocked");
        self.market.notify(owner, &subject, &body).await;
        let body = format!(
            "A reviewer blocked {what}: a second reviewer confirms or lifts it within 24 hours.\n\n\
             Why: {why}"
        );
        let subject = format!("The block of {what} waits for a second reviewer");
        let reviewers = self.ports.reviewers.as_deref();
        self.market.notify(reviewers, &subject, &body).await;
    }

    /// Pulls published version `version` of listing `id` for `why` (ADR 0032 §9's second level):
    /// its developer's choice, or a reviewer's of another account's listing with a fresh TOTP
    /// `code`. Logged like a review decision. Answers the version as its developer sees it.
    pub async fn pull(
        &self,
        principal: &Principal,
        id: &str,
        version: &str,
        input: &PullInput,
    ) -> Result<VersionView> {
        let listing = self.find(id).await?;
        let own = listing.account_id == principal.account.id;
        if own {
            self.market.may_publish(principal, id)?;
        } else {
            self.reviewable(principal, id).await?;
        }
        let found = self.ports.store.version(id, version).await?;
        let found = found.ok_or(accounts::Error::NotFound)?;
        let owner = self.ports.store.account(&listing.account_id).await?;
        let change = Move {
            listing_id: id.to_owned(),
            version: version.to_owned(),
            os: None,
            from: State::Published,
            to: State::Pulled,
            actor: principal.account.id.clone(),
            reason: Some(reason(&input.reason)?),
            at: self.ports.clock.now(),
        };
        if found.state != State::Published {
            return Err(Error::NotPublished);
        }
        // A reviewer's pull is as strong as a block, so it takes a fresh code like one.
        if !own {
            self.market
                .may_moderate(principal, input.code.as_deref())
                .await?;
        }
        if !self.ports.store.transition(&change, None).await? {
            return Err(Error::NotPublished);
        }
        let what = format!("{id} {version}");
        let why = change.reason.as_deref().unwrap_or_default();
        let body = format!(
            "{what} was pulled from the notcho marketplace: the catalog falls back to the version \
             before it and its files aren't served. Its update feed isn't served while it lists \
             this version: sign one for a published version with notcho publish --feed \
             <version>.\n\nWhy: {why}"
        );
        let to = owner.and_then(|a| a.email);
        let subject = format!("{what} was pulled");
        self.market.notify(to.as_deref(), &subject, &body).await;
        self.version_of(id, version, true).await
    }
}
