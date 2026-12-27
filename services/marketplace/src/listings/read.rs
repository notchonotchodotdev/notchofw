//! The public reads (ADR 0032 §7): anonymous, and only what was published, except a version's
//! own page, which shows its review state.

use std::cmp::Reverse;

use notcho_protocol::manifest::Version;

use super::*;

impl Listings {
    /// The listing `id` with its published versions, newest first, and their published builds.
    pub async fn listing(&self, id: &str) -> Result<ListingView> {
        let listing = self.find(id).await?;
        self.view(listing).await
    }

    /// One version, in any state, with all its builds.
    pub async fn version(&self, id: &str, version: &str) -> Result<VersionView> {
        self.find(id).await?;
        let found = self
            .ports
            .store
            .version(id, version)
            .await?
            .ok_or(accounts::Error::NotFound)?;
        let builds = self.ports.store.builds(id).await?;
        Ok(version_view(
            found,
            builds
                .into_iter()
                .filter(|b| b.version == version)
                .collect(),
        ))
    }

    /// Listings with a published version, by name, [`PAGE_SIZE`] a page.
    pub async fn search(&self, search: &Search) -> Result<Vec<ListingSummary>> {
        let page = search.page.unwrap_or(1);
        if page < 1 {
            return Err(invalid("page", "pages start at 1"));
        }
        let query = ListingQuery {
            kinds: search
                .kind
                .map_or_else(|| vec![Kind::Plugin, Kind::App, Kind::Both], Kind::matching),
            category: search.category.clone(),
            offset: (page - 1).saturating_mul(PAGE_SIZE),
            limit: PAGE_SIZE,
        };
        let found = self.ports.store.listings(&query).await?;
        Ok(found
            .into_iter()
            .map(|l| ListingSummary {
                id: l.id,
                kind: l.kind,
                name: l.name,
                summary: l.summary,
                categories: l.categories,
                icon: l.icon,
            })
            .collect())
    }

    async fn find(&self, id: &str) -> Result<Listing> {
        Ok(self
            .ports
            .store
            .listing(id)
            .await?
            .ok_or(accounts::Error::NotFound)?)
    }

    /// `listing`'s public page.
    pub(super) async fn view(&self, listing: Listing) -> Result<ListingView> {
        let account = self.ports.store.account(&listing.account_id).await?;
        let account = account.unwrap_or_default();
        let mut versions = self.ports.store.versions(&listing.id).await?;
        versions.retain(|v| v.state == State::Published);
        versions.sort_by_key(|v| Reverse(Version::parse(&v.version).ok()));
        let builds = self.ports.store.builds(&listing.id).await?;
        let versions = versions
            .into_iter()
            .map(|v| {
                let published = builds
                    .iter()
                    .filter(|b| b.version == v.version && b.state == State::Published)
                    .cloned()
                    .collect();
                version_view(v, published)
            })
            .collect();
        Ok(ListingView {
            id: listing.id,
            kind: listing.kind,
            name: listing.name,
            summary: listing.summary,
            description: listing.description,
            categories: listing.categories,
            homepage: listing.homepage,
            source: listing.source,
            support: listing.support,
            icon: listing.icon,
            screenshots: listing.screenshots,
            developer: DeveloperView {
                name: account.display_name,
                verified_domain: account.domain.filter(|_| account.domain_verified),
            },
            versions,
        })
    }
}

pub(super) fn version_view(version: ListingVersion, builds: Vec<AppBuild>) -> VersionView {
    VersionView {
        manifest: serde_json::from_str(&version.manifest).unwrap_or_default(),
        version: version.version,
        state: version.state,
        sha256: version.sha256,
        size: version.size,
        developer: version.developer,
        created_at: version.created_at,
        builds: builds.into_iter().map(build_view).collect(),
    }
}

pub(super) fn build_view(build: AppBuild) -> BuildView {
    BuildView {
        os: build.os,
        file: build.file,
        state: build.state,
        sha256: build.sha256,
        size: build.size,
    }
}
