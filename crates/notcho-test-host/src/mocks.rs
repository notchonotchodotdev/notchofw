//! What `fetch` calls get in the test host: the responses a test mocked (spec §17).

use serde::Deserialize;
use serde_json::{Map, Value as Json};

/// `test.mockFetch`: the response requests to `url` get, for `method` or, left out, any method.
#[derive(Deserialize)]
pub struct FetchMock {
    url: String,
    #[serde(default)]
    method: Option<String>,
    /// The reply's `status`, `headers` and `body`, as the bridge carries them.
    response: Map<String, Json>,
}

/// The mocked responses, latest first when several match.
#[derive(Default)]
pub struct FetchMocks(Vec<FetchMock>);

impl FetchMocks {
    pub fn add(&mut self, mock: FetchMock) {
        self.0.push(mock);
    }

    /// The reply to a `fetch` call with `args`, or why no mock matches it.
    // shortcut: reads the args and builds the reply as JSON; use notcho-protocol's `FetchArgs` and
    // `FetchReply` once the fetch bridge (T-903a) is on main.
    pub fn reply(&self, args: &Json) -> Result<Json, String> {
        let method = args["method"].as_str().unwrap_or("GET");
        let url = args["url"].as_str().unwrap_or_default();
        let mock = self
            .0
            .iter()
            .rev()
            .find(|mock| mock.url == url && mock.method.as_deref().is_none_or(|m| m == method));
        let Some(mock) = mock else {
            return Err(format!("no mockFetch matches {method} {url}"));
        };
        let mut reply = mock.response.clone();
        reply.insert("url".to_owned(), Json::from(url));
        reply.insert("redirected".to_owned(), Json::Bool(false));
        Ok(Json::Object(reply))
    }
}
