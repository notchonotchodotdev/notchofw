//! In-memory fakes of the network ports: a resolver answering from a table the test can change,
//! and an HTTP client that records requests and answers when the test says.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{
    Done, HttpClient, HttpError, HttpRequest, HttpResponse, InFlight, ResolveError, Resolver,
};

/// A DNS table. Clones share it, so a test can rebind a name after handing a clone out.
#[derive(Debug, Clone, Default)]
pub struct MemoryResolver(Arc<Mutex<HashMap<String, Vec<IpAddr>>>>);

impl MemoryResolver {
    /// The table with `host` answering `addresses`.
    #[must_use]
    pub fn with(self, host: &str, addresses: &[&str]) -> Self {
        self.set(host, addresses);
        self
    }

    /// From now on `host` answers `addresses`. Panics on an address that doesn't parse.
    pub fn set(&self, host: &str, addresses: &[&str]) {
        let parsed = addresses
            .iter()
            .map(|a| a.parse().expect("a test address parses"))
            .collect();
        lock(&self.0).insert(host.to_owned(), parsed);
    }
}

impl Resolver for MemoryResolver {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, ResolveError> {
        lock(&self.0)
            .get(host)
            .cloned()
            .ok_or_else(|| ResolveError::Failed(format!("`{host}` did not resolve")))
    }
}

struct Sent {
    request: HttpRequest,
    done: Option<Done>,
    aborted: Arc<AtomicBool>,
}

/// Records every request; [`MemoryHttpClient::respond`] answers one.
#[derive(Default)]
pub struct MemoryHttpClient(Mutex<Vec<Sent>>);

impl MemoryHttpClient {
    /// Every request sent so far, in order.
    pub fn requests(&self) -> Vec<HttpRequest> {
        lock(&self.0).iter().map(|s| s.request.clone()).collect()
    }

    /// Answers request `index` with `result`. False if there is no such request, or it was
    /// already answered or aborted.
    pub fn respond(&self, index: usize, result: Result<HttpResponse, HttpError>) -> bool {
        let done = lock(&self.0).get_mut(index).and_then(|sent| {
            let aborted = sent.aborted.load(Ordering::SeqCst);
            sent.done.take().filter(|_| !aborted)
        });
        // Answered with no lock held, so `done` may send again.
        done.map(|done| done(result)).is_some()
    }

    /// Whether request `index` was aborted.
    pub fn is_aborted(&self, index: usize) -> bool {
        lock(&self.0)
            .get(index)
            .is_some_and(|sent| sent.aborted.load(Ordering::SeqCst))
    }
}

impl HttpClient for MemoryHttpClient {
    fn send(&self, request: HttpRequest, done: Done) -> Box<dyn InFlight> {
        let aborted = Arc::new(AtomicBool::new(false));
        lock(&self.0).push(Sent {
            request,
            done: Some(done),
            aborted: Arc::clone(&aborted),
        });
        Box::new(Abort(aborted))
    }
}

struct Abort(Arc<AtomicBool>);

impl InFlight for Abort {
    fn abort(self: Box<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
