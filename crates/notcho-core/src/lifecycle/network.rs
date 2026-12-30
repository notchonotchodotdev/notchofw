//! `fetch` over the bridge (spec §11.3, §13.3): a plugin's `fetch` and `fetch.abort` calls go to
//! the [`Fetcher`], whose exchanges answer through the actor's inbox as [`Sent::Fetched`]; the
//! finished fetch answers its call. The remote images in a plugin's frames (§10.5) are fetched
//! the same way, its package images read from its installed files; both are decoded off the
//! actor, the decode comes back as [`Sent::Decoded`] and its pixels go to hosts. Unloading a
//! plugin stops its fetches and forgets its images.

use std::sync::Arc;
use std::time::Duration;

use notcho_protocol::bridge::{HostApi, HostCall as PluginCall, HostError, HostErrorName};
use notcho_protocol::component::{Component, ImageProps, ImageSrc};
use notcho_protocol::event::RequestId;
use notcho_protocol::frame::RenderFrame;
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::tree::Node;
use notcho_protocol::wire::NetworkExchange;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;

use super::{Effect, Lifecycle, PluginEvent, Sent, poster};
use crate::host::HostCall;
use crate::installer::PluginFiles;
use crate::log::{Level, Logger, Record};
use crate::network::{
    Caller, Decoder, Exchange, FetchRequest, Fetcher, HttpClient, HttpError, HttpResponse,
    IMAGE_CACHE_BYTES, Image, ImageError, Images, Purpose, Read, Stopped,
};
use crate::package::is_asset;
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

    /// Decodes images with `decoder`; without it, on the pool every plugin shares.
    #[must_use]
    pub fn with_decoder(mut self, decoder: Arc<dyn Decoder>) -> Self {
        self.images = Images::new(IMAGE_CACHE_BYTES, decoder);
        self
    }

    /// Keeps the images decoded from now on for the densest of `displays`, or for 2× without
    /// any (see [`Images::set_scale`]).
    pub fn displays_changed(&mut self, displays: &[DisplayInfo]) {
        // `f64::max` skips the NaN, so no display leaves it, which `shown_side` takes as 2×.
        let densest = displays
            .iter()
            .map(DisplayInfo::scale)
            .fold(f64::NAN, f64::max);
        self.images.set_scale(densest);
    }

    /// Serves `call` if it is `fetch` or `fetch.abort` and the network is wired, with what it
    /// asks of the core; `None` if it didn't. A fetch the policy lets through is answered when it
    /// finishes; one it refuses goes to the network log at once.
    pub(super) fn serve_fetch(
        &mut self,
        plugin: &str,
        call: &PluginCall,
        permissions: &Permissions,
    ) -> Option<Vec<Effect>> {
        let fetcher = self
            .fetcher
            .as_mut()
            .filter(|_| matches!(call.api, HostApi::Fetch | HostApi::FetchAbort))?;
        let mut effects = Vec::new();
        let outcome = if call.api == HostApi::Fetch {
            let start = &self.plugins[plugin].start;
            let caller = Caller {
                plugin,
                declared: &start.load.declared,
                scope: &start.network,
            };
            let started = parse(&call.args).and_then(|request: FetchRequest| {
                let (method, url) = (request.method.clone(), request.url.clone());
                let tag = Purpose::Call(call.id);
                fetcher
                    .fetch(&caller, permissions, tag, request)
                    .inspect_err(|error| {
                        effects.push(exchange(plugin, method, url, Err(&error.message), 0));
                    })
            });
            match started {
                Ok(()) => return Some(effects),
                Err(error) => Err(error),
            }
        } else {
            // `fetch.abort`'s argument is the id of the `fetch` call to stop.
            parse::<RequestId>(&call.args).map(|fetch| {
                effects.extend(fetcher.abort(plugin, &Purpose::Call(fetch)).map(aborted));
                Json::Null
            })
        };
        let live = self.live.get(plugin).expect("only a live plugin calls");
        live.sandbox.reply(call.id, outcome);
        Some(effects)
    }

    /// An exchange answered: the fetch it finished, if any, answers its call and goes to the
    /// network log, or goes to the decoder if it fetched an image, whose slot goes to the
    /// plugin's next queued image.
    pub(super) fn fetched(
        &mut self,
        answered: Exchange,
        result: Result<HttpResponse, HttpError>,
        permissions: &Permissions,
    ) -> Vec<Effect> {
        let fetcher = self
            .fetcher
            .as_mut()
            .expect("only the fetcher's exchanges post this");
        let Some(finished) = fetcher.on_response(answered, result) else {
            return Vec::new();
        };
        let plugin = finished.plugin.as_str();
        // A plugin's fetches stop when it unloads, so a finished one's plugin is live.
        let live = &self.live[plugin];
        match finished.tag {
            Purpose::Call(id) => {
                let ms = millis(finished.elapsed);
                let status = finished.result.as_ref().map(|r| r.status);
                let status = status.map_err(|e| e.message.as_str());
                let entry = exchange(plugin, finished.method, finished.url, status, ms);
                // A response is plain data, so it is always JSON.
                let outcome = finished
                    .result
                    .map(|r| serde_json::to_value(r).unwrap_or_default());
                live.sandbox.reply(id, outcome);
                vec![entry]
            }
            Purpose::Image(src) => {
                let post = poster(&self.post, plugin, live.generation);
                let decoded = src.clone();
                let done = Box::new(move |result| post(Sent::Decoded(decoded, result)));
                if let Err(error) = self.images.on_finished(plugin, &src, finished.result, done) {
                    not_shown(&*self.logger, plugin, &src, &error);
                }
                let start = &self.plugins[plugin].start;
                let caller = Caller {
                    plugin,
                    declared: &start.load.declared,
                    scope: &start.network,
                };
                for (url, error) in self.images.load_queued(fetcher, &caller, permissions) {
                    not_shown(&*self.logger, plugin, &url, &error);
                }
                Vec::new()
            }
        }
    }

    /// Loads the images in `plugin`'s `frame` that aren't cached or loading: remote ones as its
    /// own fetches (none without the network), package ones from its installed files. One that
    /// can't be loaded is logged and not shown.
    pub(super) fn load_images(
        &mut self,
        plugin: &str,
        frame: &RenderFrame,
        permissions: &Permissions,
    ) {
        let mut srcs = Vec::new();
        for tree in frame.slots.values().flatten() {
            images(tree, &mut srcs);
        }
        let start = &self.plugins[plugin].start;
        self.images.clear_queue(plugin);
        for src in srcs {
            let loaded = match &src {
                ImageSrc::Remote(url) => {
                    let Some(fetcher) = self.fetcher.as_mut() else {
                        continue;
                    };
                    let caller = Caller {
                        plugin,
                        declared: &start.load.declared,
                        scope: &start.network,
                    };
                    self.images
                        .load(fetcher, &caller, permissions, url)
                        .map(drop)
                }
                ImageSrc::Package(path) => {
                    let post = poster(&self.post, plugin, self.live[plugin].generation);
                    let decoded = path.clone();
                    let done = Box::new(move |result| post(Sent::Decoded(decoded, result)));
                    let read = asset(start.assets.clone(), plugin, path);
                    self.images.decode(plugin, path, read, done);
                    Ok(())
                }
            };
            if let Err(error) = loaded {
                not_shown(&*self.logger, plugin, &String::from(src), &error);
            }
        }
    }

    /// The decoder finished the live `plugin`'s image from `src`: hosts get its pixels, unless
    /// nobody waits for it any more.
    pub(super) fn decoded(
        &mut self,
        plugin: &str,
        src: String,
        result: Result<Image, ImageError>,
    ) -> Vec<Effect> {
        let awaited = self.images.on_decoded(plugin, &src, result);
        awaited.map_or_else(Vec::new, |result| match result {
            Ok(image) => vec![Effect::Port(HostCall::Image {
                plugin: plugin.to_owned(),
                src,
                image,
            })],
            Err(error) => {
                not_shown(&*self.logger, plugin, &src, &error);
                Vec::new()
            }
        })
    }

    /// Stops `plugin`'s fetches and forgets its images as it unloads: its `fetch` calls go to the
    /// network log as aborted, and hosts that were handed any images are told to forget them.
    pub(super) fn unload_fetches(&mut self, plugin: &str) -> Vec<Effect> {
        let stopped = self.fetcher.as_mut().map(|f| f.unload(plugin));
        let calls = stopped.into_iter().flatten();
        let calls = calls.filter(|stopped| matches!(stopped.tag, Purpose::Call(_)));
        let mut effects: Vec<_> = calls.map(aborted).collect();
        if self.images.unload(plugin) {
            effects.push(Effect::Port(HostCall::ForgetImages(plugin.to_owned())));
        }
        effects
    }
}

/// Adds the src of every `Image` in `node`'s tree to `srcs`.
fn images(node: &Node, srcs: &mut Vec<ImageSrc>) {
    if let Component::Image(ImageProps { src, .. }) = &node.component {
        srcs.push(src.clone());
    }
    for child in &node.children {
        images(child, srcs);
    }
}

/// Reads `plugin`'s package image `path` from its installed `files`, on the decoder's thread.
fn asset(files: Option<Arc<dyn PluginFiles>>, plugin: &str, path: &str) -> Read {
    let (plugin, path) = (plugin.to_owned(), path.to_owned());
    Box::new(move || {
        let refused = |why: String| Err(ImageError::Package(why));
        let Some(files) = files else {
            return refused("it has no package files to read".into());
        };
        if !is_asset(&path) {
            return refused("only PNG, JPEG, GIF and WebP images under assets/ are shown".into());
        }
        match files.asset(&plugin, &path) {
            Ok(Some(bytes)) => Ok(bytes),
            Ok(None) => refused(format!("the package has no {path}")),
            Err(error) => refused(format!("the package image couldn't be read: {error}")),
        }
    })
}

fn not_shown(logger: &dyn Logger, plugin: &str, src: &str, error: &ImageError) {
    logger.log(&Record {
        level: Level::Warn,
        plugin: Some(plugin),
        message: &format!("image `{src}` not shown: {error}"),
        fields: &[],
    });
}

/// A network log entry: a fetch of `plugin`'s settled with `status`, or failed with that error.
fn exchange(
    plugin: &str,
    method: String,
    url: String,
    status: Result<u16, &str>,
    ms: u64,
) -> Effect {
    Effect::Port(HostCall::Exchange(NetworkExchange {
        plugin: plugin.to_owned(),
        method,
        url,
        status: status.ok(),
        error: status.err().map(str::to_owned),
        ms,
    }))
}

/// The network log entry of a `fetch` call stopped by `fetch.abort` or an unload: the sandbox
/// rejected it with an `AbortError` (or a `TimeoutError`, which the core can't tell apart).
fn aborted(stopped: Stopped<Purpose>) -> Effect {
    let ms = millis(stopped.elapsed);
    let error = Err("AbortError");
    exchange(&stopped.plugin, stopped.method, stopped.url, error, ms)
}

fn millis(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

fn parse<T: DeserializeOwned>(args: &Json) -> Result<T, HostError> {
    T::deserialize(args).map_err(|error| HostError {
        name: HostErrorName::TypeError,
        message: error.to_string(),
    })
}
