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
        self.version_of(id, version, false).await
    }

    /// Version `version` of listing `id` with all its builds, and their reviews if `reviewed`.
    pub(super) async fn version_of(
        &self,
        id: &str,
        version: &str,
        reviewed: bool,
    ) -> Result<VersionView> {
        let found = self
            .ports
            .store
            .version(id, version)
            .await?
            .ok_or(accounts::Error::NotFound)?;
        let builds = self.ports.store.builds(id).await?;
        Ok(self.version_view(
            found,
            builds
                .into_iter()
                .filter(|b| b.version == version)
                .collect(),
            reviewed,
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

    /// `listing`'s public page: its published versions no block takes.
    pub(super) async fn view(&self, listing: Listing) -> Result<ListingView> {
        let account = self.ports.store.account(&listing.account_id).await?;
        let account = account.unwrap_or_default();
        let blocks = self.served_blocks().await?;
        let mut versions = self.ports.store.versions(&listing.id).await?;
        versions.retain(|v| {
            v.state == State::Published && !blocks.iter().any(|b| b.covers(&listing.id, &v.version))
        });
        let builds = self.ports.store.builds(&listing.id).await?;
        let published = |b: &AppBuild| b.state == State::Published;
        let versions = self.newest_first(versions, &builds, published, false);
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

    /// The views of `versions`, newest first, each with those of its `builds` that `keep` keeps.
    pub(super) fn newest_first(
        &self,
        mut versions: Vec<ListingVersion>,
        builds: &[AppBuild],
        keep: impl Fn(&AppBuild) -> bool,
        reviewed: bool,
    ) -> Vec<VersionView> {
        versions.sort_by_key(|v| Reverse(Version::parse(&v.version).ok()));
        versions
            .into_iter()
            .map(|v| {
                let own = builds
                    .iter()
                    .filter(|b| b.version == v.version && keep(b))
                    .cloned()
                    .collect();
                self.version_view(v, own, reviewed)
            })
            .collect()
    }

    /// `version`'s view with `builds`; with its review (reason and report) when `reviewed`.
    pub(super) fn version_view(
        &self,
        version: ListingVersion,
        builds: Vec<AppBuild>,
        reviewed: bool,
    ) -> VersionView {
        VersionView {
            review: reviewed.then(|| review(version.reason.clone(), version.report.as_deref())),
            url: self.download_url(version.state, &version.blob),
            manifest: serde_json::from_str(&version.manifest).unwrap_or_default(),
            version: version.version,
            state: version.state,
            sha256: version.sha256,
            size: version.size,
            developer: version.developer,
            created_at: version.created_at,
            builds: builds
                .into_iter()
                .map(|b| self.build_view(b, reviewed))
                .collect(),
        }
    }

    pub(super) fn build_view(&self, build: AppBuild, reviewed: bool) -> BuildView {
        BuildView {
            review: reviewed.then(|| review(build.reason.clone(), build.report.as_deref())),
            url: self.download_url(build.state, &build.blob),
            os: build.os,
            file: build.file,
            state: build.state,
            sha256: build.sha256,
            size: build.size,
        }
    }

    /// Where a published file downloads from; nothing else does.
    pub(super) fn download_url(&self, state: State, blob: &str) -> Option<String> {
        (state == State::Published).then(|| format!("{}/{blob}", self.market.site()))
    }
}

fn review(reason: Option<String>, report: Option<&str>) -> Review {
    Review {
        reason,
        report: report.and_then(|r| serde_json::from_str(r).ok()),
    }
}
