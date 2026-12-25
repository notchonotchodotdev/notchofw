//! The host ports (spec §6): what the core asks of the host. Every call is fire-and-forget; an
//! answer, if any, comes back later as a `HostEvent`. `RecordingHost` is the fake for all five.

use std::sync::{Mutex, PoisonError};

use notcho_protocol::event::RequestId;
use notcho_protocol::frame::{RenderFrame, StateFrame};
use notcho_protocol::permission::PermissionRequest;
use notcho_protocol::wire::{Arbitration, NetworkExchange};

pub use notcho_protocol::wire::{HostNotice, Severity};

pub use crate::network::Image;
pub use crate::services::open_url::Url;

pub trait Presenter: Send + Sync {
    fn apply_state(&self, frame: StateFrame);
    fn render(&self, frame: RenderFrame);
    /// The decoded pixels of `plugin`'s `Image` with `src` (spec §10.5), to draw in its place. A
    /// host that doesn't draw remote images ignores them.
    fn image(&self, _plugin: String, _src: String, _image: Image) {}
    /// The core forgot `plugin`'s images (it stopped, crashed or reloaded): drop the pixels it
    /// was given for them. Its next start sends them again.
    fn forget_images(&self, _plugin: String) {}
    /// A plugin's `fetch` settled or was refused, for a network log (the simulator's, §16). A
    /// host that shows none ignores it.
    fn exchange(&self, _exchange: NetworkExchange) {}
    /// Who owns the compact slots and why each alert went as it did, when it changes, for the
    /// simulator's arbitration panel (§16); only from a driver asked to arbitrate.
    fn arbitration(&self, _arbitration: Arbitration) {}
}

pub trait ClipboardPort: Send + Sync {
    /// Answered with `HostEvent::ClipboardText` carrying the same `request_id`.
    fn read_text(&self, request_id: RequestId);
    fn write_text(&self, text: String);
}

pub trait UrlOpener: Send + Sync {
    fn open(&self, url: Url);
}

pub trait PermissionPrompter: Send + Sync {
    /// Answered with `HostEvent::PermissionDecision` carrying `request.id`.
    fn prompt(&self, request: PermissionRequest);
    /// Closes the prompt for `request_id`: the core cancelled it (its 10 minutes ran out). A
    /// prompt the user already answered ignores it.
    fn dismiss(&self, request_id: RequestId);
}

/// Install results, errors and warnings the host shows the user.
pub trait Notifier: Send + Sync {
    fn notify(&self, notice: HostNotice);
}

/// One call to a host port, as `RecordingHost` saw it.
#[derive(Debug, Clone, PartialEq)]
pub enum HostCall {
    ApplyState(StateFrame),
    Render(RenderFrame),
    Image {
        plugin: String,
        src: String,
        image: Image,
    },
    ForgetImages(String),
    Exchange(NetworkExchange),
    Arbitration(Arbitration),
    ReadText(RequestId),
    WriteText(String),
    Open(Url),
    Prompt(PermissionRequest),
    Dismiss(RequestId),
    Notify(HostNotice),
}

type Hook = Box<dyn Fn(&HostCall) + Send + Sync>;

/// Records every call to every port in one ordered log. Built with `new`, it never answers, so
/// requests stay pending; built with `replying`, each call goes to the hook after it is recorded.
#[derive(Default)]
pub struct RecordingHost {
    calls: Mutex<Vec<HostCall>>,
    hook: Option<Hook>,
}

impl RecordingHost {
    pub fn new() -> Self {
        Self::default()
    }

    /// The hook may call back into this host: it runs without the log locked.
    pub fn replying(hook: impl Fn(&HostCall) + Send + Sync + 'static) -> Self {
        Self {
            calls: Mutex::default(),
            hook: Some(Box::new(hook)),
        }
    }

    pub fn calls(&self) -> Vec<HostCall> {
        self.log().clone()
    }

    fn log(&self) -> std::sync::MutexGuard<'_, Vec<HostCall>> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn record(&self, call: HostCall) {
        self.log().push(call.clone());
        if let Some(hook) = &self.hook {
            hook(&call);
        }
    }
}

impl Presenter for RecordingHost {
    fn apply_state(&self, frame: StateFrame) {
        self.record(HostCall::ApplyState(frame));
    }

    fn render(&self, frame: RenderFrame) {
        self.record(HostCall::Render(frame));
    }

    fn image(&self, plugin: String, src: String, image: Image) {
        self.record(HostCall::Image { plugin, src, image });
    }

    fn forget_images(&self, plugin: String) {
        self.record(HostCall::ForgetImages(plugin));
    }

    fn exchange(&self, exchange: NetworkExchange) {
        self.record(HostCall::Exchange(exchange));
    }

    fn arbitration(&self, arbitration: Arbitration) {
        self.record(HostCall::Arbitration(arbitration));
    }
}

impl ClipboardPort for RecordingHost {
    fn read_text(&self, request_id: RequestId) {
        self.record(HostCall::ReadText(request_id));
    }

    fn write_text(&self, text: String) {
        self.record(HostCall::WriteText(text));
    }
}

impl UrlOpener for RecordingHost {
    fn open(&self, url: Url) {
        self.record(HostCall::Open(url));
    }
}

impl PermissionPrompter for RecordingHost {
    fn prompt(&self, request: PermissionRequest) {
        self.record(HostCall::Prompt(request));
    }

    fn dismiss(&self, request_id: RequestId) {
        self.record(HostCall::Dismiss(request_id));
    }
}

impl Notifier for RecordingHost {
    fn notify(&self, notice: HostNotice) {
        self.record(HostCall::Notify(notice));
    }
}
