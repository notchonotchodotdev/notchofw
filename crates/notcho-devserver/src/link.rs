//! The browser tab the core draws into: the host ports over the socket. Only the latest tab is
//! drawn into; a second tab takes over from the first, and gets the permission prompts still
//! open, so a prompt made while no tab was open waits for one, and each plugin's latest error.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use notcho_core::host::{
    ClipboardPort, HostNotice, Notifier, PermissionPrompter, Presenter, Severity, Url, UrlOpener,
};
use notcho_core::network::Image;
use notcho_protocol::event::RequestId;
use notcho_protocol::frame::{RenderFrame, StateFrame};
use notcho_protocol::permission::PermissionRequest;
use notcho_protocol::wire::{
    Arbitration, ClipboardRead, ClipboardWrite, ImageReady, NetworkExchange, PROTOCOL_VERSIONS,
    PermissionDismiss, PluginLoaded, PluginLog, PluginPermissions, PluginStorage, PluginUnloaded,
    UrlOpen,
};
use serde::Serialize;
use serde_json::json;

/// Why a tab is closed when another takes over.
pub const TAKEN_OVER: &str = "another tab took over";

/// One tab's connection.
pub trait Peer: Send {
    /// Queues a text message; a tab that has gone drops it.
    fn send(&self, text: String);
    /// Closes the connection, telling the tab why.
    fn close(&self, reason: &str);
}

/// Images kept per plugin: a src that changes over time (`?t=<minute>`) would otherwise grow the
/// offered images for as long as the plugin runs.
pub const MAX_OFFERED_PER_PLUGIN: usize = 32;

/// The tab drawn into, if one is open.
#[derive(Default)]
pub struct Link {
    current: Mutex<Current>,
    /// The devserver's token, which image URLs carry.
    token: String,
}

#[derive(Default)]
struct Current {
    peer: Option<(u64, Box<dyn Peer>)>,
    attached: u64,
    /// The `permission.prompt` envelopes neither answered nor dismissed, by request id.
    prompts: BTreeMap<u64, String>,
    /// The images offered, by number: the latest of each plugin and source, at most
    /// [`MAX_OFFERED_PER_PLUGIN`] of a plugin's, the newest, until the core forgets them.
    images: BTreeMap<u64, Offered>,
    offered: u64,
    /// The picture a tab that attaches is sent: each display's latest state frame, by display,
    /// and each running plugin's render frames folded into one, as the tab folds them (§10.1).
    states: BTreeMap<String, StateFrame>,
    trees: BTreeMap<String, RenderFrame>,
    /// The displays the tab last listed; until it lists them, every display's frame is kept.
    displays: Option<BTreeSet<String>>,
    /// Each running plugin's `plugin.loaded` envelope, so a tab that attaches knows it runs.
    loaded: BTreeMap<String, String>,
    /// Each running plugin's latest `plugin.permissions` and `plugin.storage` envelopes, by
    /// plugin and type.
    panels: BTreeMap<(String, &'static str), String>,
    /// The latest `arbitration` envelope.
    arbitration: Option<String>,
    /// Each plugin's latest error notice, the card the tab shows, until the plugin loads again.
    errors: BTreeMap<String, String>,
}

struct Offered {
    plugin: String,
    src: String,
    png: Arc<[u8]>,
    /// Its `image.ready` envelope, for a tab that connects later.
    ready: String,
}

impl Link {
    /// A link whose image URLs carry `token`.
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            current: Mutex::default(),
            token: token.into(),
        }
    }

    /// Makes `peer` the tab drawn into, closing the one before, and sends it the current
    /// picture (the simulator empties its own when a tab connects, §16), the open prompts and the
    /// images. The ticket detaches it.
    pub fn attach(&self, peer: Box<dyn Peer>) -> u64 {
        let mut current = self.current();
        current.attached += 1;
        let ticket = current.attached;
        for frame in current.states.values() {
            peer.send(envelope("state.frame", None, frame));
        }
        // Before the trees: a tab starts a plugin that loads with none.
        let panels = current.panels.values().chain(&current.arbitration);
        for loaded in current.loaded.values().chain(panels) {
            peer.send(loaded.clone());
        }
        for frame in current.trees.values() {
            peer.send(envelope("render.frame", None, frame));
        }
        let images = current.images.values().map(|image| &image.ready);
        let messages = current.prompts.values().chain(images);
        for message in messages.chain(current.errors.values()) {
            peer.send(message.clone());
        }
        if let Some((_, before)) = current.peer.replace((ticket, peer)) {
            before.close(TAKEN_OVER);
        }
        ticket
    }

    /// The tab with `ticket` went away; one that took over from it stays.
    pub fn detach(&self, ticket: u64) {
        let mut current = self.current();
        if current.peer.as_ref().is_some_and(|(t, _)| *t == ticket) {
            current.peer = None;
        }
    }

    /// The tab listed its displays: a tab that attaches later isn't sent the state of a display
    /// that went, such as the hidden frame the core sends it after this.
    pub fn displays(&self, ids: BTreeSet<String>) {
        let mut current = self.current();
        current.states.retain(|display, _| ids.contains(display));
        current.displays = Some(ids);
    }

    /// The tab answered the prompt for `request_id`, so a tab taking over doesn't get it.
    pub fn answered(&self, request_id: RequestId) {
        self.current().prompts.remove(&request_id.0);
    }

    /// Offers `image`, the pixels the core decoded for `plugin`'s `Image` with `src`, to the tab
    /// as a PNG at a URL of its own (ADR 0011), replacing that plugin and source's last one and,
    /// past [`MAX_OFFERED_PER_PLUGIN`], the plugin's oldest.
    /// Pixels that don't fill their size, or an empty image, are not offered, so the tab keeps
    /// its placeholder.
    pub fn image(&self, plugin: &str, src: &str, image: &Image) {
        let (width, height) = (image.width, image.height);
        // The encoder panics on a short buffer rather than failing.
        if image.rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
            return;
        }
        let mut png = Vec::new();
        let encoder = PngEncoder::new(&mut png);
        if encoder
            .write_image(&image.rgba, width, height, ExtendedColorType::Rgba8)
            .is_err()
        {
            return;
        }
        let mut current = self.current();
        current
            .images
            .retain(|_, offered| (offered.plugin.as_str(), offered.src.as_str()) != (plugin, src));
        // Numbers rise, so the plugin's first is its oldest.
        let mut mine = current.images.iter().filter(|(_, o)| o.plugin == plugin);
        let oldest = mine.next().map(|(n, _)| *n);
        if mine.count() + 1 == MAX_OFFERED_PER_PLUGIN {
            current.images.remove(&oldest.unwrap_or_default());
        }
        current.offered += 1;
        let n = current.offered;
        let ready = ImageReady {
            plugin: plugin.to_owned(),
            src: src.to_owned(),
            width,
            height,
            url: format!("/images/{n}.png?token={}", self.token),
        };
        let ready = envelope("image.ready", None, ready);
        if let Some((_, peer)) = &current.peer {
            peer.send(ready.clone());
        }
        let (plugin, src, png) = (plugin.to_owned(), src.to_owned(), png.into());
        let offered = Offered {
            plugin,
            src,
            png,
            ready,
        };
        current.images.insert(n, offered);
    }

    /// The PNG of image `n`, while it is offered.
    pub fn png(&self, n: u64) -> Option<Arc<[u8]>> {
        self.current()
            .images
            .get(&n)
            .map(|image| Arc::clone(&image.png))
    }

    /// Tells the tab a plugin started, so it drops the trees of any copy before (§14.2), as the
    /// picture does, and its error card.
    pub fn plugin_loaded(&self, loaded: PluginLoaded) {
        let mut current = self.current();
        current.trees.remove(&loaded.plugin);
        current.errors.remove(&loaded.plugin);
        let text = envelope("plugin.loaded", None, &loaded);
        if let Some((_, peer)) = &current.peer {
            peer.send(text.clone());
        }
        current.loaded.insert(loaded.plugin, text);
    }

    /// Tells the tab a plugin stopped, so it drops its trees (§14.2), as the picture does.
    pub fn plugin_unloaded(&self, unloaded: PluginUnloaded) {
        let mut current = self.current();
        current.trees.remove(&unloaded.plugin);
        current.loaded.remove(&unloaded.plugin);
        current
            .panels
            .retain(|(plugin, _), _| *plugin != unloaded.plugin);
        Self::send_to(&current, "plugin.unloaded", unloaded);
    }

    /// Tells the tab what a running plugin declares and is granted, for its permission toggles;
    /// kept for a tab that attaches until the plugin unloads.
    pub fn permissions(&self, permissions: PluginPermissions) {
        self.keep(
            permissions.plugin.clone(),
            "plugin.permissions",
            &permissions,
        );
    }

    /// Tells the tab a running plugin's stored values, for its storage editor; kept for a tab
    /// that attaches until the plugin unloads.
    pub fn storage(&self, storage: PluginStorage) {
        self.keep(storage.plugin.clone(), "plugin.storage", &storage);
    }

    /// Sends a plugin's panel data to the tab and keeps it, the latest of each type, for a tab
    /// that attaches.
    fn keep(&self, plugin: String, kind: &'static str, payload: &impl Serialize) {
        let mut current = self.current();
        let text = envelope(kind, None, payload);
        if let Some((_, peer)) = &current.peer {
            peer.send(text.clone());
        }
        current.panels.insert((plugin, kind), text);
    }

    /// Sends the tab a plugin's log line, for its console (§14.2).
    pub fn plugin_log(&self, log: PluginLog) {
        self.send("plugin.log", log);
    }

    fn send(&self, kind: &str, payload: impl Serialize) {
        Self::send_to(&self.current(), kind, payload);
    }

    /// Sends while `current` is held, so a tab that attaches meanwhile gets the frame once.
    fn send_to(current: &Current, kind: &str, payload: impl Serialize) {
        if let Some((_, peer)) = &current.peer {
            peer.send(envelope(kind, None, payload));
        }
    }

    fn current(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Presenter for Link {
    fn apply_state(&self, frame: StateFrame) {
        let mut current = self.current();
        let display = frame.display.as_str().to_owned();
        let listed = current
            .displays
            .as_ref()
            .is_none_or(|ids| ids.contains(&display));
        if listed {
            current.states.insert(display, frame.clone());
        }
        Self::send_to(&current, "state.frame", frame);
    }

    fn render(&self, frame: RenderFrame) {
        let mut current = self.current();
        let folded = current
            .trees
            .entry(frame.plugin.clone())
            .or_insert_with(|| frame.clone());
        folded.seq = frame.seq;
        folded.revision = frame.revision;
        folded.slots.extend(frame.slots.clone());
        Self::send_to(&current, "render.frame", frame);
    }

    fn image(&self, plugin: String, src: String, image: Image) {
        Self::image(self, &plugin, &src, &image);
    }

    /// Sends the tab a plugin's settled fetch, for its network log; a log, so a tab that attaches
    /// later starts it empty, as its console does.
    fn exchange(&self, exchange: NetworkExchange) {
        self.send("network.exchange", exchange);
    }

    /// Sends the tab who owns the compact slots and why each alert went as it did; the latest is
    /// kept for a tab that attaches.
    fn arbitration(&self, arbitration: Arbitration) {
        let mut current = self.current();
        let text = envelope("arbitration", None, &arbitration);
        if let Some((_, peer)) = &current.peer {
            peer.send(text.clone());
        }
        current.arbitration = Some(text);
    }

    /// Stops offering the plugin's images. The tab needs no message: it dropped them with the
    /// plugin on `plugin.unloaded`.
    fn forget_images(&self, plugin: String) {
        self.current()
            .images
            .retain(|_, offered| offered.plugin != plugin);
    }
}

impl ClipboardPort for Link {
    fn read_text(&self, request_id: RequestId) {
        self.send("clipboard.read", ClipboardRead { request_id });
    }

    fn write_text(&self, text: String) {
        self.send("clipboard.write", ClipboardWrite { text });
    }
}

impl UrlOpener for Link {
    fn open(&self, url: Url) {
        let url = url.as_str().to_owned();
        self.send("url.open", UrlOpen { url });
    }
}

impl PermissionPrompter for Link {
    fn prompt(&self, request: PermissionRequest) {
        let id = request.id.0;
        let text = envelope("permission.prompt", None, request);
        let mut current = self.current();
        if let Some((_, peer)) = &current.peer {
            peer.send(text.clone());
        }
        current.prompts.insert(id, text);
    }

    fn dismiss(&self, request_id: RequestId) {
        self.current().prompts.remove(&request_id.0);
        self.send("permission.dismiss", PermissionDismiss { request_id });
    }
}

impl Notifier for Link {
    fn notify(&self, notice: HostNotice) {
        let mut current = self.current();
        if let (Severity::Error, Some(plugin)) = (notice.severity, &notice.plugin) {
            let text = envelope("host.notice", None, &notice);
            current.errors.insert(plugin.clone(), text);
        }
        Self::send_to(&current, "host.notice", notice);
    }
}

/// A §14.2 envelope, as text.
pub(crate) fn envelope(kind: &str, id: Option<&str>, payload: impl Serialize) -> String {
    let mut envelope = json!({
        "v": PROTOCOL_VERSIONS[0],
        "type": kind,
        // Frames and wire payloads are plain data, so they always serialize.
        "payload": serde_json::to_value(payload).unwrap_or_default(),
    });
    if let Some(id) = id {
        envelope["id"] = id.into();
    }
    envelope.to_string()
}
