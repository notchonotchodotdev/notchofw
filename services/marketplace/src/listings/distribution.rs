//! What the marketplace serves for hosts to check (ADR 0032 §3, §5, §9; ADR 0031's 2026-12-27
//! amendment; NOT-480): the signed catalog, the revocation list with its version blocks, the
//! developers' update feeds and the published files. All of it is public; a block is a
//! reviewer's.

use std::sync::Mutex;
use std::time::{Duration, UNIX_EPOCH};

use notcho_core::catalog::{self, CatalogFile, RevocationList};
use notcho_core::feed::{FeedError, FeedFile, Release};
use notcho_core::signature::PublicKey;
use notcho_core::trust::Pin;
use notcho_protocol::manifest::{Manifest, Version, is_semver_range};

use super::blocks::BlockView;
use super::store::VersionBlock;
use super::*;
use crate::community;
use crate::ports::CatalogListing;

/// How long a signed catalog is trusted (ADR 0031's amendment: a week, re-signed daily).
pub const CATALOG_DAYS: u64 = 7;
/// How long a built catalog or revocation list is served while nothing it is built from changes:
/// ratings and verified domains, which don't change the store's generation, show within the
/// hour, and the catalog is re-signed long before it expires.
pub const REBUILD_SECONDS: i64 = 3600;
const DAY: u64 = 86_400;
const MAX_REASON_CHARS: usize = 1000;

/// What an instance built from the store, kept with the store's generation then and when it was
/// built (ADR 0032 §5): every instance reads the same generation, so a change made through any of
/// them is seen by all.
pub(crate) struct Cache<T>(Mutex<Option<(i64, i64, T)>>);

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<T: Clone> Cache<T> {
    /// What was built at `generation`, unless it is [`REBUILD_SECONDS`] old by `now`.
    pub(crate) fn get(&self, generation: i64, now: i64) -> Option<T> {
        let kept = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (at_generation, built, value) = kept.as_ref()?;
        (*at_generation == generation && now - built < REBUILD_SECONDS).then(|| value.clone())
    }

    /// Keeps `value`, built after reading `generation`: a change made while it was built moves
    /// the generation on, so the next request builds again.
    pub(crate) fn put(&self, generation: i64, now: i64, value: T) {
        let mut kept = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *kept = Some((generation, now, value));
    }
}

/// A reviewer's block of some versions of a listing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BlockInput {
    /// An npm range, e.g. `1.3.0 || 1.3.1`.
    pub versions: String,
    /// Why, for the user and the developer.
    pub reason: String,
    /// A fresh TOTP code: every reviewer's action takes one.
    #[serde(default)]
    pub code: Option<String>,
}

impl Listings {
    /// The catalog: each plugin listing's newest published version that no block takes, with what
    /// the in-app store shows of the listing ([`CatalogListing`]), signed by the marketplace key and
    /// expiring [`CATALOG_DAYS`] days from when it was built. Listings of standalone apps only, and
    /// delisted ones, aren't in it: the in-app store installs plugins. It is built and signed again
    /// only once the store's generation moves or it is [`REBUILD_SECONDS`] old. Answers its JSON,
    /// kept as served.
    pub async fn catalog(&self) -> Result<axum::body::Bytes> {
        let generation = self.generation().await?;
        let now = self.ports.clock.now();
        if let Some(kept) = self.catalog.get(generation, now) {
            return Ok(kept);
        }
        let built = axum::body::Bytes::from(self.build_catalog().await?.to_json());
        self.catalog.put(generation, now, built.clone());
        Ok(built)
    }

    /// The store's generation ([`ListingStore::generation`]), which every instance's caches go by.
    pub(crate) async fn generation(&self) -> Result<i64> {
        Ok(self.ports.store.generation().await?)
    }

    async fn build_catalog(&self) -> Result<CatalogFile> {
        let query = ListingQuery {
            kinds: Kind::Plugin.matching(),
            category: None,
            offset: 0,
            limit: i64::MAX,
        };
        let blocks = self.served_blocks().await?;
        let mut entries = Vec::new();
        for listing in self.ports.store.listings(&query).await? {
            let versions = self.ports.store.versions(&listing.id).await?;
            let newest = versions
                .iter()
                .filter(|v| v.state == State::Published)
                .filter(|v| !blocks.iter().any(|b| b.covers(&v.listing_id, &v.version)))
                .filter_map(|v| self.entry(v))
                .max_by(|(a, ..), (b, ..)| a.cmp(b));
            let Some((_, entry, permissions)) = newest else {
                continue;
            };
            let account = self.ports.store.account(&listing.account_id).await?;
            let account = account.unwrap_or_default();
            let (count, sum) = self.ports.store.rating_totals(&listing.id).await?;
            entries.push(CatalogListing {
                listing: entry,
                name: listing.name,
                summary: listing.summary,
                category: listing.categories.into_iter().next(),
                domain: account.domain.filter(|_| account.domain_verified),
                rating: community::average(count, sum),
                permissions,
            });
        }
        let now = u64::try_from(self.ports.clock.now()).unwrap_or_default();
        let expires = now + CATALOG_DAYS * DAY;
        Ok(self.ports.signer.catalog(&entries, expires).await?)
    }

    /// A published version as a catalog entry, with its version to compare by and its manifest's
    /// permissions.
    fn entry(&self, version: &ListingVersion) -> Option<(Version, catalog::Listing, Vec<String>)> {
        let (manifest, _) = Manifest::parse(&version.manifest).ok()?;
        let developer: PublicKey = version.developer.parse().ok()?;
        let release = Release {
            version: version.version.clone(),
            notcho: manifest.engines().to_owned(),
            url: self.download_url(version.state, &version.blob)?,
            sha256: version.sha256.clone(),
            size: u64::try_from(version.size).ok()?,
        };
        let entry = catalog::Listing {
            id: version.listing_id.clone(),
            developer: developer.fingerprint(),
            release,
        };
        let permissions = manifest.permissions().iter();
        let permissions = permissions.map(|p| p.as_str().to_owned()).collect();
        Some((manifest.version().clone(), entry, permissions))
    }

    /// The revocation list: the version blocks not lifted and an unblock of each lifted one (so
    /// hosts that kept it drop it), oldest first. Key revocations come with
    /// the feature that makes them, license revocations from the payments
    /// (`Payments::revocations`, which keeps the list it built).
    pub async fn revocations(&self) -> Result<RevocationList> {
        let (blocks, unblocks) = self.block_entries().await?;
        Ok(RevocationList {
            v: 1,
            blocks,
            unblocks,
            ..RevocationList::default()
        })
    }

    /// Blocks the `versions` of listing `id` for `reason` (ADR 0032 §9's third level): signed by
    /// the marketplace key, kept with who blocked them, and served in the revocation list at once;
    /// the catalog leaves them out. A reviewer's, not of their own listing; a second reviewer
    /// confirms it ([`Listings::act_on_block`]).
    pub async fn block(
        &self,
        principal: &Principal,
        id: &str,
        input: &BlockInput,
    ) -> Result<BlockView> {
        self.reviewable(principal, id).await?;
        let versions = input.versions.trim();
        // An empty range would read as every version: "*" says so on purpose.
        if versions.is_empty() || !is_semver_range(versions) {
            return Err(invalid(
                "versions",
                "give the versions as an npm range, e.g. 1.3.0 || 1.3.1",
            ));
        }
        let reason = input.reason.trim();
        if reason.is_empty() || reason.chars().count() > MAX_REASON_CHARS {
            return Err(invalid("reason", "give a reason of up to 1000 characters"));
        }
        self.market
            .may_moderate(principal, input.code.as_deref())
            .await?;
        // Read before the block, so a failure here doesn't hide one already made.
        let owner = self.owner_email(id).await?;
        let at = self.ports.clock.now();
        let signed_at = u64::try_from(at).unwrap_or_default();
        let block = self
            .ports
            .signer
            .block(id, versions, reason, signed_at)
            .await?;
        let mut kept = VersionBlock {
            id: 0,
            block,
            actor: principal.account.id.clone(),
            at,
        };
        kept.id = self.ports.store.insert_block(&kept).await?;
        let view = BlockView::of(kept, Vec::new(), at);
        self.mail_block(owner.as_deref(), &view).await;
        Ok(view)
    }

    /// Takes listing `id`'s update feed (ADR 0031's feed), as `notcho feed` signed it: it must
    /// read, name this plugin, be signed by a key linked to the account (or one its rotations
    /// reach) and not have expired. It is served as it was sent. A delisted listing takes none.
    pub async fn put_feed(&self, principal: &Principal, id: &str, bytes: &[u8]) -> Result<()> {
        self.owned_listed(principal, id).await?;
        let refused = |e: FeedError| Error::InvalidFeed(e.to_string());
        let feed = FeedFile::parse(bytes).map_err(refused)?;
        let seconds = u64::try_from(self.ports.clock.now()).unwrap_or_default();
        let now = UNIX_EPOCH + Duration::from_secs(seconds);
        feed.verify(id, &Pin::NotInstalled, &[], now)
            .map_err(refused)?;
        let linked = self.ports.store.keys(&principal.account.id).await?;
        let trusted = linked
            .iter()
            .filter_map(|l| l.key.parse().ok())
            .any(|key| feed.verify(id, &Pin::Key(key), &[], now).is_ok());
        if !trusted {
            return Err(Error::KeyNotLinked);
        }
        if let Some(pulled) = self.pulled_in(id, &feed.feed).await? {
            let why = format!(
                "it lists {pulled}, which was pulled: sign one for a published version, e.g. with \
                 notcho publish --feed <version>"
            );
            return Err(Error::InvalidFeed(why));
        }
        let text = String::from_utf8_lossy(bytes);
        self.ports
            .store
            .set_feed(id, &text, self.ports.clock.now())
            .await?;
        Ok(())
    }

    /// Listing `id`'s update feed, as its developer sent it; none once delisted, nor while it
    /// lists a pulled version. The developer signed it, so the marketplace can't leave that version
    /// out: hosts get no feed until the developer signs one without it.
    pub async fn feed(&self, id: &str) -> Result<String> {
        if community::delisted(self.ports.store.as_ref(), id).await? {
            return Err(accounts::Error::NotFound.into());
        }
        let feed = self.ports.store.feed(id).await?;
        let feed = feed.ok_or(accounts::Error::NotFound)?;
        let read: Value = serde_json::from_str(&feed).unwrap_or_default();
        if self.pulled_in(id, &read["feed"]).await?.is_some() {
            return Err(accounts::Error::NotFound.into());
        }
        Ok(feed)
    }

    /// The first version the signed `feed` object of listing `id` lists that was pulled.
    async fn pulled_in(&self, id: &str, feed: &Value) -> Result<Option<String>> {
        let versions = self.ports.store.versions(id).await?;
        let pulled = |listed: &&str| {
            (versions.iter()).any(|v| v.state == State::Pulled && v.version == *listed)
        };
        let releases = feed["versions"].as_array().into_iter().flatten();
        let mut listed = releases.filter_map(|release| release["version"].as_str());
        Ok(listed.find(pulled).map(str::to_owned))
    }

    /// A published file, by its path (`p/<id>/<version>/…` or `a/<id>/<version>/…`, ADR 0032 §3);
    /// none once its listing is delisted, its version isn't published (pulled) or a block takes it.
    // shortcut: the service serves these from the blob store until R2's CDN serves the paths.
    pub async fn download(&self, path: &str) -> Result<Vec<u8>> {
        let segment = |s: &str| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        };
        let named = match path.split_once('/') {
            Some(("p" | "a", rest)) if rest.split('/').all(segment) => rest.split_once('/'),
            _ => None,
        };
        let Some((listing, rest)) = named else {
            return Err(accounts::Error::NotFound.into());
        };
        let version = rest.split('/').next().unwrap_or_default();
        let published = self.ports.store.version(listing, version).await?;
        if published.is_none_or(|v| v.state != State::Published)
            || community::delisted(self.ports.store.as_ref(), listing).await?
            || self.blocked(listing, version).await?
        {
            return Err(accounts::Error::NotFound.into());
        }
        let found = self.ports.blobs.get(path).await?;
        Ok(found.ok_or(accounts::Error::NotFound)?)
    }
}
