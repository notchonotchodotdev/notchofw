//! The clipboard and openUrl services (spec §11.3, §13.1): each call passes the permission check,
//! gesture window included, then becomes a host port call; `clipboard.readText` waits for the
//! host's `ClipboardText` for at most 5 s.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::host::{HostCall as PortCall, Url};
use notcho_core::permissions::Permissions;
use notcho_core::scheduler::{ClockScheduler, Scheduler};
use notcho_core::services::clipboard::{Answer, Clipboard, READ_TIMEOUT};
use notcho_core::services::{Plugin, Served, serve};
use notcho_protocol::bridge::{HostApi, HostCall, HostErrorName, HostOutcome, HostReply};
use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission::{self, ClipboardRead, ClipboardWrite, OpenUrl};
use serde_json::{Value, json};

const PLUGIN: &str = "com.example.focus";
const OTHER: &str = "com.example.other";
const DECLARED: &[Permission] = &[ClipboardRead, ClipboardWrite, OpenUrl];

struct World {
    clock: Arc<VirtualClock>,
    timers: ClockScheduler,
    permissions: Permissions,
    clipboard: Clipboard,
}

impl World {
    /// Every permission granted to both plugins, and a handler of each just started.
    fn new() -> Self {
        let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
        let mut permissions = Permissions::default();
        for plugin in [PLUGIN, OTHER] {
            permissions.set_grants(plugin, DECLARED.to_vec());
            permissions.user_gesture(plugin, Duration::ZERO);
        }
        Self {
            timers: ClockScheduler::new(clock.clone()),
            clock,
            permissions,
            clipboard: Clipboard::default(),
        }
    }

    fn call_as(&mut self, plugin: &str, id: u64, api: HostApi, args: Value) -> Served {
        let call = HostCall {
            id: RequestId(id),
            api,
            args,
        };
        let plugin = Plugin {
            id: plugin,
            declared: DECLARED,
            storage: None,
        };
        serve(
            call,
            plugin,
            &self.permissions,
            &mut self.clipboard,
            self.clock.monotonic(),
            &self.timers,
        )
        .expect("these services serve the call")
    }

    fn call(&mut self, api: HostApi, args: Value) -> Served {
        self.call_as(PLUGIN, 1, api, args)
    }

    /// Starts a read and returns the request id the host is asked with.
    fn read_as(&mut self, plugin: &str, id: u64) -> RequestId {
        let served = self.call_as(plugin, id, HostApi::ClipboardReadText, json!(null));
        assert_eq!(served.reply, None, "the reply waits for the host");
        match served.effect {
            Some(PortCall::ReadText(request)) => request,
            other => panic!("expected a clipboard read, got {other:?}"),
        }
    }

    fn answer(&mut self, request: RequestId, text: Option<&str>) -> Option<Answer> {
        self.clipboard
            .on_text(request, text.map(str::to_owned), &self.timers)
    }

    /// Lets `by` pass and collects what the clipboard answers for due timers.
    fn advance(&mut self, by: Duration) -> Vec<Answer> {
        self.clock.advance(by);
        let mut answers = Vec::new();
        let clipboard = &mut self.clipboard;
        self.timers
            .fire_due(&mut |id| answers.extend(clipboard.on_timer(id)));
        answers
    }
}

fn ok(id: u64, value: Value) -> Option<HostReply> {
    Some(HostReply {
        id: RequestId(id),
        outcome: HostOutcome::Ok(value),
    })
}

fn answered(plugin: &str, id: u64, text: &str) -> Option<Answer> {
    Some(Answer {
        plugin: plugin.to_owned(),
        reply: ok(id, json!(text)).unwrap(),
    })
}

fn error_name(served: &Served) -> HostErrorName {
    assert_eq!(served.effect, None, "a refused call reaches no port");
    match &served.reply {
        Some(HostReply {
            outcome: HostOutcome::Error(error),
            ..
        }) => error.name,
        other => panic!("expected an error, got {other:?}"),
    }
}

#[test]
fn the_read_timeout_is_five_seconds() {
    assert_eq!(READ_TIMEOUT, Duration::from_secs(5));
}

#[test]
fn write_text_writes_and_replies_at_once() {
    let mut world = World::new();
    let served = world.call(HostApi::ClipboardWriteText, json!("copied"));
    assert_eq!(
        served,
        Served {
            effect: Some(PortCall::WriteText("copied".to_owned())),
            reply: ok(1, Value::Null),
        }
    );
}

#[test]
fn write_text_needs_a_string() {
    let mut world = World::new();
    for args in [json!(null), json!(1), json!({ "text": "x" })] {
        let served = world.call(HostApi::ClipboardWriteText, args);
        assert_eq!(error_name(&served), HostErrorName::TypeError);
    }
}

#[test]
fn read_text_resolves_with_the_host_s_text() {
    let mut world = World::new();
    let request = world.read_as(PLUGIN, 4);
    assert_eq!(
        world.answer(request, Some("hello")),
        answered(PLUGIN, 4, "hello")
    );
    assert_eq!(
        world.timers.next_deadline(),
        None,
        "the timeout is cancelled"
    );
}

#[test]
fn a_clipboard_holding_no_text_resolves_empty() {
    let mut world = World::new();
    let request = world.read_as(PLUGIN, 4);
    assert_eq!(world.answer(request, None), answered(PLUGIN, 4, ""));
}

#[test]
fn a_reply_that_never_comes_resolves_empty_after_5_s() {
    let mut world = World::new();
    let request = world.read_as(PLUGIN, 4);
    assert_eq!(
        world.advance(READ_TIMEOUT - Duration::from_millis(1)),
        vec![]
    );
    assert_eq!(
        world.advance(Duration::from_millis(1)),
        vec![answered(PLUGIN, 4, "").unwrap()]
    );
    assert_eq!(
        world.answer(request, Some("late")),
        None,
        "a late reply is ignored"
    );
}

#[test]
fn reads_are_matched_by_request_even_across_plugins() {
    let mut world = World::new();
    let first = world.read_as(PLUGIN, 1);
    let second = world.read_as(OTHER, 1);
    assert_ne!(first, second, "each read gets its own host request");
    assert_eq!(world.answer(second, Some("b")), answered(OTHER, 1, "b"));
    assert_eq!(world.answer(first, Some("a")), answered(PLUGIN, 1, "a"));
    assert_eq!(world.answer(first, Some("again")), None, "answered once");
}

#[test]
fn an_unknown_request_or_timer_is_ignored() {
    let mut world = World::new();
    world.read_as(PLUGIN, 1);
    assert_eq!(world.answer(RequestId(999), Some("x")), None);
    let other = world.timers.set_timeout(Duration::from_secs(1));
    assert_eq!(world.clipboard.on_timer(other), None);
}

#[test]
fn open_url_opens_a_checked_url() {
    let mut world = World::new();
    let served = world.call(HostApi::OpenUrl, json!("https://notchonotcho.dev/docs"));
    assert_eq!(
        served,
        Served {
            effect: Some(PortCall::Open(
                Url::parse("https://notchonotcho.dev/docs").unwrap()
            )),
            reply: ok(1, Value::Null),
        }
    );
}

#[test]
fn open_url_refuses_other_schemes_and_non_strings() {
    let mut world = World::new();
    for args in [
        json!("javascript:alert(1)"),
        json!("file:///etc/passwd"),
        json!("notch://x"),
        json!("http://example.com"),
        json!("mailto:a@example.com?bcc=evil@example.com"),
        json!(42),
    ] {
        let served = world.call(HostApi::OpenUrl, args);
        assert_eq!(error_name(&served), HostErrorName::TypeError);
    }
}

#[test]
fn every_gated_api_needs_a_gesture_within_1_s() {
    let calls = [
        (HostApi::ClipboardReadText, json!(null)),
        (HostApi::ClipboardWriteText, json!("x")),
        (HostApi::OpenUrl, json!("https://example.com")),
    ];
    for (api, args) in calls {
        let mut world = World::new();
        world.clock.advance(Duration::from_millis(999));
        assert!(
            world.call(api, args.clone()).effect.is_some(),
            "{api:?} inside the window"
        );
        world.clock.advance(Duration::from_millis(1));
        let served = world.call(api, args);
        assert_eq!(
            error_name(&served),
            HostErrorName::GestureRequiredError,
            "{api:?}"
        );
    }
    assert_eq!(World::new().timers.next_deadline(), None);
}

#[test]
fn every_api_needs_its_permission_declared_and_granted() {
    for api in [
        HostApi::ClipboardReadText,
        HostApi::ClipboardWriteText,
        HostApi::OpenUrl,
    ] {
        let mut world = World::new();
        let call = HostCall {
            id: RequestId(1),
            api,
            args: json!("https://example.com"),
        };
        let undeclared = Plugin {
            id: PLUGIN,
            declared: &[],
            storage: None,
        };
        let served = serve(
            call,
            undeclared,
            &world.permissions,
            &mut world.clipboard,
            Duration::ZERO,
            &world.timers,
        )
        .unwrap();
        assert_eq!(
            error_name(&served),
            HostErrorName::PermissionNotDeclaredError
        );
        world.permissions.set_grants(PLUGIN, vec![]);
        let served = world.call(api, json!("https://example.com"));
        assert_eq!(error_name(&served), HostErrorName::PermissionDeniedError);
        assert_eq!(
            world.timers.next_deadline(),
            None,
            "a refused read arms nothing"
        );
    }
}
