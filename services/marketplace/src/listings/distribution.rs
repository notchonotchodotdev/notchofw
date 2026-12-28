//! What the marketplace serves for hosts to check (ADR 0032 §3, §5, §9; ADR 0031's 2026-12-27
//! amendment; NOT-480): the signed catalog, the revocation list with its version blocks, the
//! developers' update feeds and the published files. All of it is public; a block is a
//! reviewer's.

use std::time::{Duration, UNIX_EPOCH};

use notcho_core::catalog::{self, Block, CatalogFile, RevocationList};
use notcho_core::feed::{FeedError, FeedFile, Release};
use notcho_core::signature::PublicKey;
use notcho_core::trust::Pin;
use notcho_protocol::manifest::{Manifest, Version, is_semver_range};

use super::store::VersionBlock;
use super::*;
use crate::community;
use crate::ports::CatalogListing;

/// How long a signed catalog is trusted (ADR 0031's amendment: a week, re-signed daily).
pub const CATALOG_DAYS: u64 = 7;
const DAY: u64 = 86_400;
const MAX_REASON_CHARS: usize = 1000;

/// A reviewer's block of some versions of a listing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BlockInput {
    /// An npm range, e.g. `1.3.0 || 1.3.1`.
    pub versions: String,
    /// Why, for the user and the developer.
    pub reason: String,
}

impl Listings {
    /// The catalog: each plugin listing's newest published version that no block takes, with what
    /// the in-app store shows of the listing ([`CatalogListing`]), signed by the marketplace key and
    /// expiring [`CATALOG_DAYS`] days from now. Listings of standalone apps only, and delisted ones,
    /// aren't in it: the in-app store installs plugins.
    // shortcut: signed on each request, with one query per listing; the CDN caches it, but build it
    // in the worker once there are many listings.
    pub async fn catalog(&self) -> Result<CatalogFile> {
        let query = ListingQuery {
            kinds: Kind::Plugin.matching(),
            category: None,
            offset: 0,
            limit: i64::MAX,
        };
        let blocks = self.ports.store.blocks().await?;
        let mut entries = Vec::new();
        for listing in self.ports.store.listings(&query).await? {
            let versions = self.ports.store.versions(&listing.id).await?;
            let newest = versions
                .iter()
                .filter(|v| v.state == State::Published)
                .filter(|v| {
                    !blocks
                        .iter()
                        .any(|b| b.block.covers(&v.listing_id, &v.version))
                })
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

    /// The revocation list: the version blocks, oldest first. Key and license revocations come
    /// with the features that make them.
    pub async fn revocations(&self) -> Result<RevocationList> {
        let blocks = self.ports.store.blocks().await?;
        Ok(RevocationList {
            v: 1,
            blocks: blocks.into_iter().map(|b| b.block).collect(),
            ..RevocationList::default()
        })
    }

    /// Blocks the `versions` of listing `id` for `reason` (ADR 0032 §9's third level): signed by
    /// the marketplace key, kept with who blocked them, and served in the revocation list; the
    /// catalog leaves them out. A reviewer's, not of their own listing.
    pub async fn block(
        &self,
        principal: &Principal,
        id: &str,
        input: &BlockInput,
    ) -> Result<Block> {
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
        let block = self.ports.signer.block(id, versions, reason).await?;
        let kept = VersionBlock {
            block,
            actor: principal.account.id.clone(),
            at: self.ports.clock.now(),
        };
        self.ports.store.insert_block(&kept).await?;
        Ok(kept.block)
    }

    /// Takes listing `id`'s update feed (ADR 0031's feed), as `notcho feed` signed it: it must
    /// read, name this plugin, be signed by a key linked to the account (or one its rotations
    /// reach) and not have expired. It is served as it was sent.
    pub async fn put_feed(&self, principal: &Principal, id: &str, bytes: &[u8]) -> Result<()> {
        self.owned(principal, id).await?;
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
        let text = String::from_utf8_lossy(bytes);
        self.ports
            .store
            .set_feed(id, &text, self.ports.clock.now())
            .await?;
        Ok(())
    }

    /// Listing `id`'s update feed, as its developer sent it; none once delisted.
    pub async fn feed(&self, id: &str) -> Result<String> {
        if community::delisted(self.ports.store.as_ref(), id).await? {
            return Err(accounts::Error::NotFound.into());
        }
        let feed = self.ports.store.feed(id).await?;
        Ok(feed.ok_or(accounts::Error::NotFound)?)
    }

    /// A published file, by its path (`p/<id>/…` or `a/<id>/…`, ADR 0032 §3); none once its
    /// listing is delisted.
    // shortcut: the service serves these from the blob store until R2's CDN serves the paths.
    pub async fn download(&self, path: &str) -> Result<Vec<u8>> {
        let segment = |s: &str| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        };
        let listing = match path.split_once('/') {
            Some(("p" | "a", rest)) if rest.split('/').all(segment) => rest.split('/').next(),
            _ => None,
        };
        let Some(listing) = listing else {
            return Err(accounts::Error::NotFound.into());
        };
        if community::delisted(self.ports.store.as_ref(), listing).await? {
            return Err(accounts::Error::NotFound.into());
        }
        let found = self.ports.blobs.get(path).await?;
        Ok(found.ok_or(accounts::Error::NotFound)?)
    }
}
