//! What follows a block, and pulling a version (ADR 0032 §9's process and second level;
//! NOT-534). A block is served the moment a reviewer makes it, as the ADR's emergency path: a
//! second reviewer confirms it, and reviewers see the blocks waiting for one
//! ([`Listings::open_blocks`]). The developer appeals a block once; a reviewer other than the
//! one who blocked answers the appeal, upholding or lifting it. Any reviewer may lift a block that
//! no appeal waits on. Each step is a row of the block's append-only history, taken once. A lifted
//! block leaves the revocation list and the catalog. A pulled version (its developer's or a
//! reviewer's choice) leaves the catalog, which falls back to the version before it, and its
//! files aren't served.

use notcho_core::catalog::Block;

use super::store::{BlockAction, BlockEvent, VersionBlock};
use super::*;

const MAX_REASON_CHARS: usize = 1000;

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
}

impl BlockView {
    pub(super) fn of(kept: VersionBlock, events: Vec<BlockEvent>) -> Self {
        Self {
            id: kept.id,
            block: kept.block,
            at: kept.at,
            events,
        }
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
        Ok(blocks
            .into_iter()
            .filter(|b| listing.is_none_or(|id| b.block.plugin == id))
            .map(|b| {
                let mine = events.iter().filter(|e| e.block == b.id).cloned().collect();
                (b.actor.clone(), BlockView::of(b, mine))
            })
            .collect())
    }

    /// The blocks of listing `listing` (or of every listing), oldest first, with their histories.
    pub async fn blocks_of(&self, listing: Option<&str>) -> Result<Vec<BlockView>> {
        let histories = self.histories(listing).await?;
        Ok(histories.into_iter().map(|(_, view)| view).collect())
    }

    /// The blocks hosts are told of: every block not lifted, oldest first.
    pub(super) async fn served_blocks(&self) -> Result<Vec<Block>> {
        let views = self.blocks_of(None).await?;
        Ok(views
            .into_iter()
            .filter(|b| !b.has(BlockAction::Lift))
            .map(|b| b.block)
            .collect())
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
    /// lift. Confirming and answering an appeal take a reviewer other than the one who blocked.
    /// Answers the block as it is then.
    pub async fn act_on_block(
        &self,
        principal: &Principal,
        id: &str,
        block: i64,
        action: BlockAction,
        why: &str,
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
        let event = BlockEvent {
            block,
            action,
            actor: principal.account.id.clone(),
            reason: reason(why)?,
            at: self.ports.clock.now(),
        };
        if view.has(BlockAction::Lift) || !self.ports.store.block_event(&event).await? {
            return Err(Error::AlreadyDecided);
        }
        view.events.push(event);
        Ok(view)
    }

    /// Pulls published version `version` of listing `id` for `why` (ADR 0032 §9's second level):
    /// its developer's choice, or a reviewer's of another account's listing. Logged like a review
    /// decision. Answers the version as its developer sees it.
    pub async fn pull(
        &self,
        principal: &Principal,
        id: &str,
        version: &str,
        input: &PullInput,
    ) -> Result<VersionView> {
        let listing = self.find(id).await?;
        if listing.account_id == principal.account.id {
            self.market.may_publish(principal, id)?;
        } else {
            self.reviewable(principal, id).await?;
        }
        let found = self.ports.store.version(id, version).await?;
        let found = found.ok_or(accounts::Error::NotFound)?;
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
        if found.state != State::Published || !self.ports.store.transition(&change, None).await? {
            return Err(Error::NotPublished);
        }
        self.version_of(id, version, true).await
    }
}
