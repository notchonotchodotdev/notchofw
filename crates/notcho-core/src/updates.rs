//! Checking installed plugins' update feeds (ADR 0031's amendment, spec §13.6). [`Updates`] sends
//! the requests, a feed's and then its newest version's package, through the network port, follows
//! redirects to `https://` URLs, and hands back what arrived; the [`crate::manager::Manager`]
//! verifies it and installs the package through the usual update prompt. With a marketplace, its
//! revocation list is fetched alongside, anonymously (ADR 0032 §5). Answers come back on the
//! network's threads and reach the actor through the `post` it was given. The in-app store's
//! catalog and downloads go the same way (ADR 0032 §8, [`crate::store`]).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use url::{Host, Url};

use crate::catalog::{CATALOG_LIMIT, REVOCATIONS_LIMIT};
use crate::feed::{FEED_LIMIT, FeedError, Release};
use crate::l10n::Message;
use crate::license::REFRESH_LIMIT;
use crate::network::{HttpClient, HttpError, HttpRequest, HttpResponse};
use crate::scheduler::{Scheduler, TimerId};

/// How long after launch the first check runs.
pub const FIRST_CHECK: Duration = Duration::from_secs(60);
/// How often the checks run after that.
pub const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How often the host asks for the token of a paid plugin it lacks one for, after opening its
/// Buy… or Restore Purchase… page (NOT-537).
pub const CLAIM_EVERY: Duration = Duration::from_secs(30);
/// How many times it asks then: ten minutes' worth.
pub const CLAIM_TRIES: u32 = 20;
/// How long a feed's exchange may take.
pub const FEED_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a package's download may take.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// The most redirects one request follows.
pub const MAX_REDIRECTS: usize = 5;
/// The marketplace (ADR 0032), unless [`MARKET_VAR`] names another (a staging one).
pub const MARKET_URL: &str = "https://market.notchonotcho.dev";
/// The environment variable that overrides [`MARKET_URL`], as the CLI's does.
pub const MARKET_VAR: &str = "NOTCHO_MARKET_URL";
/// What answers for the marketplace's revocation list carry in place of a plugin id, which is
/// never empty.
pub(crate) const REVOCATIONS: &str = "";
/// What answers for the marketplace's catalog carry in place of a plugin id, which never has `/`.
pub(crate) const CATALOG: &str = "/catalog";
/// What answers for license refreshes carry in place of a plugin id.
pub(crate) const LICENSES: &str = "/licenses";

/// An exchange's outcome, posted back to the actor for [`Updates::answered`].
#[derive(Debug)]
pub struct Answer {
    exchange: u64,
    result: Result<HttpResponse, HttpError>,
}

/// Where answers go: the actor's inbox, which hands them to the manager.
pub type Post = Arc<dyn Fn(Answer) + Send + Sync>;

/// What arrived for a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arrived {
    /// Its feed's bytes.
    Feed(Vec<u8>),
    /// The package of a release its feed listed.
    Package(Release, Vec<u8>),
}

struct Pending {
    plugin: String,
    request: HttpRequest,
    redirects: usize,
    /// The release a download is for; `None` for a feed.
    release: Option<Release>,
}

/// The update checks in flight and the timer of the next one.
pub struct Updates {
    client: Arc<dyn HttpClient>,
    post: Post,
    /// Outlive a rebuilt core, so an answer to an earlier core's request matches nothing.
    ids: Arc<AtomicU64>,
    pending: BTreeMap<u64, Pending>,
    timer: Option<TimerId>,
    /// The marketplace's origin; `None` fetches no revocation list or catalog.
    market: Option<String>,
}

impl Updates {
    /// Checks go through `client`, answers to `post`; exchanges are numbered on `ids`.
    pub fn new(client: Arc<dyn HttpClient>, post: Post, ids: Arc<AtomicU64>) -> Self {
        Self {
            client,
            post,
            ids,
            pending: BTreeMap::new(),
            timer: None,
            market: None,
        }
    }

    /// Fetches the revocation list of the marketplace at `market` (its `https://` origin) with
    /// each daily check, `<market>/v1/revocations`, and its catalog for the store,
    /// `<market>/v1/catalog`.
    #[must_use]
    pub fn with_market(mut self, market: &str) -> Self {
        self.market = Some(market.trim_end_matches('/').to_owned());
        self
    }

    /// Whether it knows a marketplace.
    pub(crate) fn has_market(&self) -> bool {
        self.market.is_some()
    }

    /// Arms the next check `after` from now.
    pub(crate) fn arm(&mut self, after: Duration, timers: &dyn Scheduler) {
        self.timer = Some(timers.set_timeout(after));
    }

    pub(crate) fn owns(&self, timer: TimerId) -> bool {
        self.timer == Some(timer)
    }

    /// Whether a request for `plugin` is in flight.
    pub(crate) fn is_checking(&self, plugin: &str) -> bool {
        self.pending.values().any(|p| p.plugin == plugin)
    }

    /// Forgets every check in flight: their answers match nothing when they come.
    pub(crate) fn forget(&mut self) {
        self.pending.clear();
    }

    /// Fetches `url` for `plugin`: its feed, or with a `release` that release's package. Only an
    /// `https://` URL with a host name is fetched: names resolve through the port's filtering
    /// resolver, which an address written in the URL would bypass.
    pub(crate) fn fetch(
        &mut self,
        plugin: &str,
        url: Url,
        release: Option<Release>,
    ) -> Result<(), UpdateError> {
        if !reachable(&url) {
            return Err(UpdateError::Address {
                url: url.to_string(),
            });
        }
        let (timeout, max_body) = release.as_ref().map_or((FEED_TIMEOUT, FEED_LIMIT), |r| {
            (
                DOWNLOAD_TIMEOUT,
                usize::try_from(r.size).unwrap_or(usize::MAX),
            )
        });
        self.get(plugin, url, release, timeout, max_body);
        Ok(())
    }

    /// Fetches the marketplace's revocation list, unless there is none or it is in flight. It is
    /// anonymous: no header, no body.
    pub(crate) fn fetch_revocations(&mut self) -> Result<(), UpdateError> {
        self.fetch_market(REVOCATIONS, "revocations", REVOCATIONS_LIMIT, None)
    }

    /// Posts a refresh request's JSON `body` to `<market>/v1/licenses/refresh` (ADR 0033 §4),
    /// unless there is no marketplace or one is in flight.
    pub(crate) fn refresh_licenses(&mut self, body: Vec<u8>) -> Result<(), UpdateError> {
        self.fetch_market(LICENSES, "licenses/refresh", REFRESH_LIMIT, Some(body))
    }

    /// `<market>/<path>`, when there is a marketplace.
    pub(crate) fn market_page(&self, path: &str) -> Option<String> {
        Some(format!("{}/{path}", self.market.as_ref()?))
    }

    /// Fetches the marketplace's catalog, anonymously, unless there is no marketplace or it is in
    /// flight.
    pub(crate) fn fetch_catalog(&mut self) -> Result<(), UpdateError> {
        self.fetch_market(CATALOG, "catalog", CATALOG_LIMIT, None)
    }

    /// Fetches `<market>/v1/<path>` as `key`, unless there is no marketplace or it is in flight:
    /// a `GET`, or a JSON `POST` of `body`.
    fn fetch_market(
        &mut self,
        key: &str,
        path: &str,
        limit: usize,
        body: Option<Vec<u8>>,
    ) -> Result<(), UpdateError> {
        let Some(market) = &self.market else {
            return Ok(());
        };
        if self.is_checking(key) {
            return Ok(());
        }
        let list = format!("{market}/v1/{path}");
        let url = Url::parse(&list)
            .ok()
            .filter(reachable)
            .ok_or(UpdateError::Address { url: list })?;
        let Some(body) = body else {
            self.get(key, url, None, FEED_TIMEOUT, limit);
            return Ok(());
        };
        let request = HttpRequest {
            method: "POST".to_owned(),
            url,
            headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
            body,
            timeout: FEED_TIMEOUT,
            max_body: limit,
        };
        self.send(Pending {
            plugin: key.to_owned(),
            request,
            redirects: 0,
            release: None,
        });
        Ok(())
    }

    fn get(
        &mut self,
        plugin: &str,
        url: Url,
        release: Option<Release>,
        timeout: Duration,
        max_body: usize,
    ) {
        let request = HttpRequest {
            method: "GET".to_owned(),
            url,
            headers: Vec::new(),
            body: Vec::new(),
            timeout,
            max_body,
        };
        self.send(Pending {
            plugin: plugin.to_owned(),
            request,
            redirects: 0,
            release,
        });
    }

    fn send(&mut self, pending: Pending) {
        let exchange = self.ids.fetch_add(1, Ordering::Relaxed);
        let post = Arc::clone(&self.post);
        let request = pending.request.clone();
        self.pending.insert(exchange, pending);
        // Nothing aborts a check: an answer for a plugin gone meanwhile is dropped when it comes.
        drop(self.client.send(
            request,
            Box::new(move |result| post(Answer { exchange, result })),
        ));
    }

    /// The plugin `answer` is for and what arrived, or why nothing did; `None` for an answer this
    /// core didn't ask for, or a redirect it followed.
    pub(crate) fn answered(
        &mut self,
        answer: Answer,
    ) -> Option<(String, Result<Arrived, UpdateError>)> {
        let mut pending = self.pending.remove(&answer.exchange)?;
        let url = pending.request.url.to_string();
        let arrived = match answer.result {
            Err(error) => Err(UpdateError::Fetch {
                url,
                error: error.to_string(),
            }),
            Ok(response) if matches!(response.status, 301 | 302 | 303 | 307 | 308) => {
                let next = location(&response)
                    .and_then(|to| pending.request.url.join(to).ok())
                    .filter(|to| reachable(to) && pending.redirects < MAX_REDIRECTS);
                let Some(next) = next else {
                    return Some((pending.plugin, Err(UpdateError::Redirect { url })));
                };
                pending.request.url = next;
                pending.redirects += 1;
                self.send(pending);
                return None;
            }
            Ok(response) if !(200..300).contains(&response.status) => Err(UpdateError::Status {
                url,
                status: response.status,
            }),
            Ok(response) => Ok(match pending.release {
                None => Arrived::Feed(response.body),
                Some(release) => Arrived::Package(release, response.body),
            }),
        };
        Some((pending.plugin, arrived))
    }
}

/// Whether `url` may be fetched: `https://` with a host name.
pub(crate) fn reachable(url: &Url) -> bool {
    url.scheme() == "https" && matches!(url.host(), Some(Host::Domain(_)))
}

fn location(response: &HttpResponse) -> Option<&str> {
    response
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("location"))
        .map(|(_, value)| value.as_str())
}

/// Why a plugin wasn't updated from its feed. Each is logged and the next check tries again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    Fetch {
        url: String,
        error: String,
    },
    Status {
        url: String,
        status: u16,
    },
    /// Too many redirects, or one that isn't to an `https://` URL with a host name.
    Redirect {
        url: String,
    },
    /// Not an `https://` URL with a host name.
    Address {
        url: String,
    },
    Feed(FeedError),
}

impl UpdateError {
    /// What went wrong, for the user (ADR 0021).
    #[must_use]
    pub fn message(&self) -> Message {
        match self {
            Self::Fetch { url, error } => Message::new("update-fetch")
                .arg("url", url.as_str())
                .arg("error", error.as_str()),
            Self::Status { url, status } => Message::new("update-status")
                .arg("url", url.as_str())
                .arg("status", u64::from(*status)),
            Self::Redirect { url } => Message::new("update-redirect").arg("url", url.as_str()),
            Self::Address { url } => Message::new("update-address").arg("url", url.as_str()),
            Self::Feed(e) => e.message(),
        }
    }
}

impl From<FeedError> for UpdateError {
    fn from(error: FeedError) -> Self {
        Self::Feed(error)
    }
}
