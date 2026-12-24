//! `fetch` over the bridge (spec §11.3, §13.3): a plugin's `fetch` and `fetch.abort` calls go to
//! the [`Fetcher`], whose exchanges answer through the actor's inbox as [`Sent::Fetched`]; the
//! finished fetch answers its call. The remote images in a plugin's frames (§10.5) are fetched
//! the same way, its package images read from its installed files; both are decoded off the
//! actor, the decode comes back as [`Sent::Decoded`] and its pixels go to hosts. Unloading a
//! plugin stops its fetches and forgets its images.

use std::sync::Arc;

use notcho_protocol::bridge::{HostApi, HostCall as PluginCall, HostError, HostErrorName};
use notcho_protocol::component::{Component, ImageProps, ImageSrc};
use notcho_protocol::event::RequestId;
use notcho_protocol::frame::RenderFrame;
use notcho_protocol::tree::Node;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;

use super::{Effect, Lifecycle, PluginEvent, Sent, poster};
use crate::host::HostCall;
use crate::installer::PluginFiles;
use crate::log::{Level, Logger, Record};
use crate::network::{
    Caller, Decoder, Exchange, Fetcher, HttpClient, HttpError, HttpResponse, IMAGE_CACHE_BYTES,
    Image, ImageError, Images, Purpose, Read,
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
            let started = parse(&call.args).and_then(|request| {
                fetcher.fetch(&caller, permissions, Purpose::Call(call.id), request)
            });
            match started {
                Ok(()) => return true,
                Err(error) => Err(error),
            }
        } else {
            // `fetch.abort`'s argument is the id of the `fetch` call to stop.
            parse::<RequestId>(&call.args).map(|fetch| {
                fetcher.abort(plugin, &Purpose::Call(fetch));
                Json::Null
            })
        };
        let live = self.live.get(plugin).expect("only a live plugin calls");
        live.sandbox.reply(call.id, outcome);
        true
    }

    /// An exchange answered: the fetch it finished, if any, answers its call, or goes to the
    /// decoder if it fetched an image, whose slot goes to the plugin's next queued image.
    pub(super) fn fetched(
        &mut self,
        exchange: Exchange,
        result: Result<HttpResponse, HttpError>,
        permissions: &Permissions,
    ) {
        let fetcher = self
            .fetcher
            .as_mut()
            .expect("only the fetcher's exchanges post this");
        let Some(finished) = fetcher.on_response(exchange, result) else {
            return;
        };
        let plugin = finished.plugin.as_str();
        // A plugin's fetches stop when it unloads, so a finished one's plugin is live.
        let live = &self.live[plugin];
        match finished.tag {
            Purpose::Call(id) => {
                // A response is plain data, so it is always JSON.
                let outcome = finished
                    .result
                    .map(|r| serde_json::to_value(r).unwrap_or_default());
                live.sandbox.reply(id, outcome);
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

    /// Stops `plugin`'s fetches and forgets its images as it unloads; hosts that were handed any
    /// are told to forget them too.
    pub(super) fn unload_fetches(&mut self, plugin: &str) -> Option<Effect> {
        if let Some(fetcher) = &mut self.fetcher {
            fetcher.unload(plugin);
        }
        let shown = self.images.unload(plugin);
        shown.then(|| Effect::Port(HostCall::ForgetImages(plugin.to_owned())))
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
            return refused("a side-loaded plugin's package images aren't loaded yet".into());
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

fn parse<T: DeserializeOwned>(args: &Json) -> Result<T, HostError> {
    T::deserialize(args).map_err(|error| HostError {
        name: HostErrorName::TypeError,
        message: error.to_string(),
    })
}
