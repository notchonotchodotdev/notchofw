//! Plugins' fetches (spec §13.3): checked, sent, redirected and limited. The [`Fetcher`] never
//! waits: each exchange's answer comes back through its `Deliver` sink, and its owner hands it to
//! [`Fetcher::on_response`], which follows a redirect or finishes the fetch.

use std::mem;
use std::sync::Arc;
use std::time::Duration;

use notcho_protocol::bridge::{HostApi, HostError};
use notcho_protocol::permission::Permission;

use super::policy::{self, Route, Scope, blocked, type_error};
use super::{HttpClient, HttpError, HttpRequest, HttpResponse, InFlight, MAX_BODY};
use crate::clock::Clock;
use crate::permissions::Permissions;

/// Fetches one plugin may have running at once; more wait their turn (spec §13.2).
pub const MAX_CONCURRENT: usize = 4;
/// Fetches one plugin may have waiting for a slot; more are refused (spec §13.3).
pub const MAX_WAITING: usize = 64;
/// Redirects followed before a fetch fails.
pub const MAX_REDIRECTS: usize = 5;
/// The whole fetch, every redirect included, from when it starts running.
pub const TOTAL_TIMEOUT: Duration = Duration::from_secs(30);

/// What a plugin asks to fetch: the bridge's `fetch` argument.
pub use notcho_protocol::bridge::FetchArgs as FetchRequest;
/// What a fetch settles to: the bridge's `fetch` reply.
pub use notcho_protocol::bridge::FetchReply as FetchResponse;

/// The plugin fetching: its id, the permissions its manifest declares, and where it may fetch.
#[derive(Debug, Clone, Copy)]
pub struct Caller<'a> {
    pub plugin: &'a str,
    pub declared: &'a [Permission],
    pub scope: &'a Scope,
}

/// One exchange sent through a client, named so its answer finds its fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exchange(u64);

/// Where exchanges' answers go, from whichever thread the client answers on. The owner passes
/// each back to [`Fetcher::on_response`] on its own thread.
pub type Deliver = Arc<dyn Fn(Exchange, Result<HttpResponse, HttpError>) + Send + Sync>;

/// A fetch that settled, with the tag it was started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished<T> {
    pub plugin: String,
    pub tag: T,
    pub result: Result<FetchResponse, HostError>,
    /// The method and URL the plugin asked for, before any redirect.
    pub method: String,
    pub url: String,
    /// From when it was sent to when it settled, redirects included.
    pub elapsed: Duration,
}

/// A fetch stopped before it settled (aborted, or its plugin unloaded), for the network log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped<T> {
    pub plugin: String,
    pub tag: T,
    /// The method and URL the plugin asked for, before any redirect.
    pub method: String,
    pub url: String,
    /// From when it was sent to when it stopped; zero for one still waiting for a slot.
    pub elapsed: Duration,
}

struct Fetch<T> {
    plugin: String,
    tag: T,
    /// The URL asked for.
    asked: String,
    scope: Scope,
    route: Route,
    /// The next exchange to send.
    request: HttpRequest,
    redirects: usize,
}

impl<T> Fetch<T> {
    fn finish(self, result: Result<FetchResponse, HostError>, elapsed: Duration) -> Finished<T> {
        Finished {
            plugin: self.plugin,
            tag: self.tag,
            result,
            method: self.request.method,
            url: self.asked,
            elapsed,
        }
    }

    fn stop(self, elapsed: Duration) -> Stopped<T> {
        Stopped {
            plugin: self.plugin,
            tag: self.tag,
            method: self.request.method,
            url: self.asked,
            elapsed,
        }
    }
}

impl<T> Running<T> {
    /// Stops the exchange at `now`.
    fn stop(self, now: Duration) -> Stopped<T> {
        self.in_flight.abort();
        self.fetch.stop(now.saturating_sub(self.started))
    }
}

struct Running<T> {
    fetch: Fetch<T>,
    exchange: Exchange,
    started: Duration,
    in_flight: Box<dyn InFlight>,
}

/// Sends exchanges and numbers them.
struct Sender {
    public: Arc<dyn HttpClient>,
    localhost: Arc<dyn HttpClient>,
    clock: Arc<dyn Clock>,
    deliver: Deliver,
    next: u64,
}

impl Sender {
    fn start<T>(&mut self, fetch: Fetch<T>, started: Duration) -> Running<T> {
        let exchange = Exchange(self.next);
        self.next += 1;
        let client = match fetch.route {
            Route::Public => &self.public,
            Route::Localhost => &self.localhost,
        };
        let deliver = Arc::clone(&self.deliver);
        let in_flight = client.send(
            fetch.request.clone(),
            Box::new(move |result| deliver(exchange, result)),
        );
        Running {
            fetch,
            exchange,
            started,
            in_flight,
        }
    }
}

/// Every plugin's fetches. Tags name a plugin's fetches for [`Fetcher::abort`], so each plugin
/// keeps its tags unique among its unfinished fetches.
pub struct Fetcher<T> {
    sender: Sender,
    running: Vec<Running<T>>,
    /// In the order they were asked for.
    waiting: Vec<Fetch<T>>,
}

impl<T: PartialEq> Fetcher<T> {
    /// `public` carries every request through the filtering resolver; `localhost` only the
    /// developer-mode requests to this machine.
    pub fn new(
        public: Arc<dyn HttpClient>,
        localhost: Arc<dyn HttpClient>,
        clock: Arc<dyn Clock>,
        deliver: Deliver,
    ) -> Self {
        Self {
            sender: Sender {
                public,
                localhost,
                clock,
                deliver,
                next: 0,
            },
            running: Vec::new(),
            waiting: Vec::new(),
        }
    }

    /// Starts `caller`'s fetch, or queues it behind the plugin's [`MAX_CONCURRENT`] running ones.
    /// An error refuses it before anything is sent.
    pub fn fetch(
        &mut self,
        caller: &Caller<'_>,
        grants: &Permissions,
        tag: T,
        request: FetchRequest,
    ) -> Result<(), HostError> {
        let now = self.sender.clock.monotonic();
        grants.check(caller.plugin, caller.declared, HostApi::Fetch, now)?;
        let url = policy::parse(&request.url)?;
        policy::check_request(&request.method, &request.headers)?;
        let route = policy::route(caller.scope, &url)?;
        let fetch = Fetch {
            plugin: caller.plugin.to_owned(),
            tag,
            asked: url.to_string(),
            scope: caller.scope.clone(),
            route,
            request: HttpRequest {
                method: request.method,
                url,
                headers: request.headers,
                body: request.body,
                timeout: TOTAL_TIMEOUT,
                max_body: MAX_BODY,
            },
            redirects: 0,
        };
        if self.running_for(caller.plugin) < MAX_CONCURRENT {
            let running = self.sender.start(fetch, now);
            self.running.push(running);
        } else if self
            .waiting
            .iter()
            .filter(|f| f.plugin == caller.plugin)
            .count()
            < MAX_WAITING
        {
            self.waiting.push(fetch);
        } else {
            return Err(type_error(format!(
                "too many fetches: at most {MAX_CONCURRENT} run and {MAX_WAITING} wait at once"
            )));
        }
        Ok(())
    }

    /// Takes an exchange's answer. Returns the fetch it settled, or `None` when a redirect was
    /// followed or nobody waits for the exchange any more (aborted, unloaded).
    pub fn on_response(
        &mut self,
        exchange: Exchange,
        result: Result<HttpResponse, HttpError>,
    ) -> Option<Finished<T>> {
        let index = self.running.iter().position(|r| r.exchange == exchange)?;
        let Running { fetch, started, .. } = self.running.swap_remove(index);
        let elapsed = self.sender.clock.monotonic().saturating_sub(started);
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                let failure = failure(&fetch.request, &error);
                return Some(self.settle(fetch, Err(failure), elapsed));
            }
        };
        let Some(location) = policy::location(&response) else {
            let done = FetchResponse {
                url: fetch.request.url.to_string(),
                redirected: fetch.redirects > 0,
                status: response.status,
                headers: response.headers,
                body: response.body,
            };
            return Some(self.settle(fetch, Ok(done), elapsed));
        };
        match next_hop(&fetch, response.status, location, elapsed) {
            Ok((request, route)) => {
                let next = Fetch {
                    request,
                    route,
                    redirects: fetch.redirects + 1,
                    ..fetch
                };
                let running = self.sender.start(next, started);
                self.running.push(running);
                None
            }
            Err(error) => Some(self.settle(fetch, Err(error), elapsed)),
        }
    }

    /// Stops `plugin`'s fetch tagged `tag`, running or waiting, and returns it, if there was
    /// one. Nothing settles it.
    pub fn abort(&mut self, plugin: &str, tag: &T) -> Option<Stopped<T>> {
        let is_it = |f: &Fetch<T>| f.plugin == plugin && f.tag == *tag;
        if let Some(index) = self.running.iter().position(|r| is_it(&r.fetch)) {
            let now = self.sender.clock.monotonic();
            let stopped = self.running.swap_remove(index).stop(now);
            self.start_waiting(plugin);
            return Some(stopped);
        }
        let index = self.waiting.iter().position(is_it)?;
        Some(self.waiting.remove(index).stop(Duration::ZERO))
    }

    /// Stops every fetch of `plugin`, as it unloads, and returns them.
    pub fn unload(&mut self, plugin: &str) -> Vec<Stopped<T>> {
        let now = self.sender.clock.monotonic();
        let (gone, kept): (Vec<_>, _) = mem::take(&mut self.running)
            .into_iter()
            .partition(|r| r.fetch.plugin == plugin);
        self.running = kept;
        let (waiting, kept): (Vec<_>, _) = mem::take(&mut self.waiting)
            .into_iter()
            .partition(|f| f.plugin == plugin);
        self.waiting = kept;
        let stopped = gone.into_iter().map(|running| running.stop(now));
        let never_sent = waiting.into_iter().map(|f| f.stop(Duration::ZERO));
        stopped.chain(never_sent).collect()
    }

    fn running_for(&self, plugin: &str) -> usize {
        self.running
            .iter()
            .filter(|r| r.fetch.plugin == plugin)
            .count()
    }

    /// Finishes `fetch`; its slot goes to the plugin's longest-waiting fetch.
    fn settle(
        &mut self,
        fetch: Fetch<T>,
        result: Result<FetchResponse, HostError>,
        elapsed: Duration,
    ) -> Finished<T> {
        self.start_waiting(&fetch.plugin);
        fetch.finish(result, elapsed)
    }

    /// Starts `plugin`'s next waiting fetch. Only called as one of its slots frees.
    fn start_waiting(&mut self, plugin: &str) {
        if let Some(index) = self.waiting.iter().position(|f| f.plugin == plugin) {
            let fetch = self.waiting.remove(index);
            let now = self.sender.clock.monotonic();
            let running = self.sender.start(fetch, now);
            self.running.push(running);
        }
    }
}

/// The exchange a redirect to `location` makes, checked like the first one, with what is left
/// of the time budget.
fn next_hop<T>(
    fetch: &Fetch<T>,
    status: u16,
    location: &str,
    elapsed: Duration,
) -> Result<(HttpRequest, Route), HostError> {
    let current = &fetch.request;
    if fetch.redirects == MAX_REDIRECTS {
        return Err(type_error(format!("more than {MAX_REDIRECTS} redirects")));
    }
    let remaining = TOTAL_TIMEOUT
        .checked_sub(elapsed)
        .filter(|r| !r.is_zero())
        .ok_or_else(|| timed_out(current))?;
    let url = current
        .url
        .join(location)
        .map_err(|e| policy::invalid_url(location, &e))?;
    let route = policy::route(&fetch.scope, &url)?;
    if fetch.route == Route::Public && route == Route::Localhost {
        return Err(blocked(format!(
            "`{}` redirects to `{url}`: only a plugin's own requests may reach localhost",
            current.url
        )));
    }
    let mut next = policy::redirected(current, status, url);
    next.timeout = remaining;
    Ok((next, route))
}

fn failure(request: &HttpRequest, error: &HttpError) -> HostError {
    let url = &request.url;
    match error {
        HttpError::Blocked { .. } => blocked(error.to_string()),
        HttpError::TimedOut => timed_out(request),
        HttpError::BodyTooLarge => type_error(format!(
            "the response body is over {} MB",
            MAX_BODY / (1024 * 1024)
        )),
        HttpError::Failed(why) => type_error(format!("fetching `{url}` failed: {why}")),
    }
}

fn timed_out(request: &HttpRequest) -> HostError {
    let seconds = TOTAL_TIMEOUT.as_secs();
    type_error(format!(
        "fetching `{}` took more than {seconds} s",
        request.url
    ))
}
