//! What `fetch` calls get in the test host: the responses a test mocked (spec §17). The mocks are
//! the network's HTTP client, so the core's fetch policy (permission, `network.hosts`, redirects)
//! runs in front of them as in the app.

use std::sync::{Mutex, MutexGuard, PoisonError};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use notcho_core::network::{Done, HttpClient, HttpError, HttpRequest, HttpResponse, InFlight};
use serde::de::Error;
use serde::{Deserialize, Deserializer};
use url::Url;

/// `test.mockFetch`: the response requests to `url` get, for `method` or, left out, any method.
#[derive(Deserialize)]
pub struct FetchMock {
    #[serde(deserialize_with = "url")]
    url: Url,
    #[serde(default)]
    method: Option<String>,
    #[serde(deserialize_with = "response")]
    response: HttpResponse,
}

/// The mocked responses, latest first when several match, and the first request none matched.
#[derive(Default)]
pub struct FetchMocks(Mutex<Mocks>);

#[derive(Default)]
struct Mocks {
    mocks: Vec<FetchMock>,
    unmatched: Option<String>,
}

impl FetchMocks {
    pub fn add(&self, mock: FetchMock) {
        lock(&self.0).mocks.push(mock);
    }

    /// Why the first request since the last call matched no mock, if one didn't.
    pub fn take_unmatched(&self) -> Option<String> {
        lock(&self.0).unmatched.take()
    }

    fn answer(&self, request: &HttpRequest) -> Result<HttpResponse, HttpError> {
        let mut mocks = lock(&self.0);
        let method = &request.method;
        let mock = mocks.mocks.iter().rev().find(|mock| {
            mock.url == request.url && mock.method.as_ref().is_none_or(|m| m == method)
        });
        if let Some(mock) = mock {
            return Ok(mock.response.clone());
        }
        let message = format!("no mockFetch matches {method} {}", request.url);
        mocks.unmatched.get_or_insert(message.clone());
        Err(HttpError::Failed(message))
    }
}

impl HttpClient for FetchMocks {
    /// Answers at once; `done` is called with no lock held, so it may send again.
    fn send(&self, request: HttpRequest, done: Done) -> Box<dyn InFlight> {
        done(self.answer(&request));
        Box::new(Answered)
    }
}

/// An exchange a mock answered as it was sent: there is nothing left to stop.
struct Answered;

impl InFlight for Answered {
    fn abort(self: Box<Self>) {}
}

fn url<'de, D: Deserializer<'de>>(value: D) -> Result<Url, D::Error> {
    Url::parse(&String::deserialize(value)?).map_err(D::Error::custom)
}

/// A response as the bridge carries it: the body in base64.
fn response<'de, D: Deserializer<'de>>(value: D) -> Result<HttpResponse, D::Error> {
    #[derive(Deserialize)]
    struct Response {
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
    }
    let Response {
        status,
        headers,
        body,
    } = Response::deserialize(value)?;
    let body = STANDARD.decode(body).map_err(D::Error::custom)?;
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::*;

    #[test]
    fn an_exchange_is_answered_as_it_is_sent_so_aborting_it_does_nothing() {
        let request = HttpRequest {
            method: "GET".to_owned(),
            url: Url::parse("https://example.com/").unwrap(),
            headers: Vec::new(),
            body: Vec::new(),
            timeout: Duration::from_secs(1),
            max_body: notcho_core::network::MAX_BODY,
        };
        let answered = Arc::new(AtomicBool::new(false));
        let seen = answered.clone();
        let in_flight = FetchMocks::default().send(
            request,
            Box::new(move |result| seen.store(result.is_err(), Ordering::SeqCst)),
        );
        in_flight.abort();
        assert!(answered.load(Ordering::SeqCst));
    }
}
