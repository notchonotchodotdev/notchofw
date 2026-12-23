//! `fetch` over the bridge (spec §11.3, §13.3): a plugin's `fetch` and `fetch.abort` calls go to
//! the [`Fetcher`], whose exchanges answer through the actor's inbox as [`Sent::Fetched`]; the
//! finished fetch answers its call. Unloading a plugin stops its fetches.

use std::sync::Arc;

use notcho_protocol::bridge::{HostApi, HostCall as PluginCall, HostError, HostErrorName};
use notcho_protocol::event::RequestId;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;

use super::{Lifecycle, PluginEvent, Sent};
use crate::network::{Caller, Exchange, Fetcher, HttpClient, HttpError, HttpResponse};
use crate::permissions::Permissions;

impl Lifecycle {
    /// Serves `fetch` through the network: `public` carries every request through the filtering
    /// resolver, `localhost` only developer-mode requests to this machine. Without it `fetch` is
    /// refused.
    #[must_use]
    pub fn with_network(
        mut self,
        public: Arc<dyn HttpClient>,
        localhost: Arc<dyn HttpClient>,
    ) -> Self {
        let post = Arc::clone(&self.post);
        let deliver = Arc::new(move |exchange, result| {
            post(PluginEvent {
                // The exchange finds its fetch, whichever plugin and start it belongs to.
                plugin: String::new(),
                generation: 0,
                sent: Sent::Fetched(exchange, result),
            });
        });
        let clock = Arc::clone(&self.clock);
        self.fetcher = Some(Fetcher::new(public, localhost, clock, deliver));
        self
    }

    /// Serves `call` if it is `fetch` or `fetch.abort` and the network is wired; returns whether
    /// it did. A fetch the policy lets through is answered when it finishes.
    pub(super) fn serve_fetch(
        &mut self,
        plugin: &str,
        call: &PluginCall,
        permissions: &Permissions,
    ) -> bool {
        let Some(fetcher) = self
            .fetcher
            .as_mut()
            .filter(|_| matches!(call.api, HostApi::Fetch | HostApi::FetchAbort))
        else {
            return false;
        };
        let outcome = if call.api == HostApi::Fetch {
            let start = &self.plugins[plugin].start;
            let caller = Caller {
                plugin,
                declared: &start.load.declared,
                scope: &start.network,
            };
            let started = parse(&call.args)
                .and_then(|request| fetcher.fetch(&caller, permissions, call.id, request));
            match started {
                Ok(()) => return true,
                Err(error) => Err(error),
            }
        } else {
            // `fetch.abort`'s argument is the id of the `fetch` call to stop.
            parse::<RequestId>(&call.args).map(|fetch| {
                fetcher.abort(plugin, &fetch);
                Json::Null
            })
        };
        let live = self.live.get(plugin).expect("only a live plugin calls");
        live.sandbox.reply(call.id, outcome);
        true
    }

    /// An exchange answered: the fetch it finished, if any, answers its call.
    pub(super) fn fetched(&mut self, exchange: Exchange, result: Result<HttpResponse, HttpError>) {
        let fetcher = self
            .fetcher
            .as_mut()
            .expect("only the fetcher's exchanges post this");
        let Some(finished) = fetcher.on_response(exchange, result) else {
            return;
        };
        // A plugin's fetches stop when it unloads, so a finished one's plugin is live.
        let live = &self.live[&finished.plugin];
        // A response is plain data, so it is always JSON.
        let outcome = finished
            .result
            .map(|r| serde_json::to_value(r).unwrap_or_default());
        live.sandbox.reply(finished.tag, outcome);
    }

    /// Stops `plugin`'s fetches as it unloads.
    pub(super) fn unload_fetches(&mut self, plugin: &str) {
        if let Some(fetcher) = &mut self.fetcher {
            fetcher.unload(plugin);
        }
    }
}

fn parse<T: DeserializeOwned>(args: &Json) -> Result<T, HostError> {
    T::deserialize(args).map_err(|error| HostError {
        name: HostErrorName::TypeError,
        message: error.to_string(),
    })
}
