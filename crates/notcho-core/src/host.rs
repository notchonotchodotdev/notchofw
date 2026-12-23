//! The host ports (spec §6): what the core asks of the host. Every call is fire-and-forget; an
//! answer, if any, comes back later as a `HostEvent`. `RecordingHost` is the fake for all five.

use std::sync::{Mutex, PoisonError};

use notcho_protocol::event::RequestId;
use notcho_protocol::frame::{RenderFrame, StateFrame};
use notcho_protocol::permission::PermissionRequest;

pub trait Presenter: Send + Sync {
    fn apply_state(&self, frame: StateFrame);
    fn render(&self, frame: RenderFrame);
}

pub trait ClipboardPort: Send + Sync {
    /// Answered with `HostEvent::ClipboardText` carrying the same `request_id`.
    fn read_text(&self, request_id: RequestId);
    fn write_text(&self, text: String);
}

pub trait UrlOpener: Send + Sync {
    // shortcut: a plain string until the openUrl service (T-905) adds the checked `Url` type.
    fn open(&self, url: String);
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostNotice {
    pub severity: Severity,
    /// The plugin it is about, if any.
    pub plugin: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// One call to a host port, as `RecordingHost` saw it.
#[derive(Debug, Clone, PartialEq)]
pub enum HostCall {
    ApplyState(StateFrame),
    Render(RenderFrame),
    ReadText(RequestId),
    WriteText(String),
    Open(String),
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
    fn open(&self, url: String) {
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
