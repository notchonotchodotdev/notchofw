//! `fetch` over the bridge (spec §11.3, §13.3): the lifecycle hands a plugin's `fetch` calls to the
//! fetcher, answers them when their exchanges finish, stops them on `fetch.abort`, and stops every
//! one of a plugin's fetches when it unloads.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use notcho_core::clock::VirtualClock;
use notcho_core::host::HostCall;
use notcho_core::lifecycle::{Effect, Lifecycle, PluginEvent, Start};
use notcho_core::log::{CapturingLogger, Level};
use notcho_core::network::{HttpError, HttpResponse, MemoryHttpClient, Scope};
use notcho_core::permissions::Permissions;
use notcho_core::sandbox::{FakeEngine, FakeJob, Load, Outbound};
use notcho_core::scheduler::ClockScheduler;
use notcho_protocol::bridge::{HostApi, HostError, HostErrorName, LoadInfo};
use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission;
use notcho_protocol::tree::Mode;
use notcho_protocol::wire::NetworkExchange;
use serde_json::{Value as Json, json};

const PLUGIN: &str = "com.example.weather";

fn start(scope: Scope) -> Start {
    let info: LoadInfo = serde_json::from_value(json!({
        "plugin": { "id": PLUGIN, "version": "1.0.0" },
        "hostVersion": "1.0.0", "platform": "macos", "environment": "test", "features": [], "generation": 0,
        "storage": null, "granted": [], "preferences": {}, "state": "compact",
        "display": {
            "id": "built-in", "bounds": { "x": 0.0, "y": 0.0, "width": 1512.0, "height": 982.0 },
            "scale": 2.0, "notch": null, "menuBarHeight": 32.0, "isBuiltin": true,
        },
    }))
    .unwrap();
    Start {
        load: Load {
            plugin: PLUGIN.to_owned(),
            bundle: "export default {}".to_owned(),
            declared: vec![Permission::Network],
            source_map: None,
        },
        store: None,
        assets: None,
        info,
        mode: Mode::Production,
        network: scope,
    }
}

fn hosts(hosts: &[&str]) -> Scope {
    Scope {
        hosts: hosts.iter().map(|&h| h.to_owned()).collect(),
        developer: false,
    }
}

type Posted = Arc<Mutex<Vec<PluginEvent>>>;

struct Rig {
    life: Lifecycle,
    engine: FakeEngine,
    posted: Posted,
    public: Arc<MemoryHttpClient>,
    localhost: Arc<MemoryHttpClient>,
    clock: Arc<VirtualClock>,
    timers: Arc<ClockScheduler>,
    permissions: Permissions,
    /// What the lifecycle asked of the rest of the core, since it started.
    effects: Vec<Effect>,
}

impl Rig {
    fn new(scope: Scope) -> Self {
        let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
        let posted = Posted::default();
        let engine = FakeEngine::default();
        let (public, localhost) = (Arc::default(), Arc::default());
        let life = Lifecycle::new(
            Arc::new(engine.clone()),
            {
                let posted = posted.clone();
                Arc::new(move |event| lock(&posted).push(event))
            },
            clock.clone(),
            Arc::new(CapturingLogger::new(Level::Debug)),
        )
        .with_network(Arc::clone(&public) as _, Arc::clone(&localhost) as _);
        let mut permissions = Permissions::default();
        permissions.set_grants(PLUGIN, vec![Permission::Network]);
        let mut rig = Self {
            life,
            engine,
            posted,
            public,
            localhost,
            timers: Arc::new(ClockScheduler::new(clock.clone())),
            clock,
            permissions,
            effects: Vec::new(),
        };
        rig.life.start(start(scope), &*rig.timers);
        rig.pump();
        rig
    }

    fn pump(&mut self) {
        loop {
            let events: Vec<_> = lock(&self.posted).drain(..).collect();
            if events.is_empty() {
                return;
            }
            for event in events {
                let effects = self.life.on_event(event, &self.permissions, &*self.timers);
                self.effects.extend(effects);
            }
        }
    }

    fn call(&mut self, id: u64, api: HostApi, args: Json) {
        self.engine.send(Outbound::Call {
            id: RequestId(id),
            api,
            args,
        });
        self.pump();
    }

    fn fetch(&mut self, id: u64, url: &str) {
        let args = json!({ "method": "GET", "url": url, "headers": [], "body": "" });
        self.call(id, HostApi::Fetch, args);
    }

    fn respond(&mut self, index: usize, result: Result<HttpResponse, HttpError>) -> bool {
        let answered = self.public.respond(index, result);
        self.pump();
        answered
    }

    fn replies(&self) -> Vec<(u64, Result<Json, HostError>)> {
        self.engine
            .jobs()
            .into_iter()
            .filter_map(|job| match job {
                FakeJob::Reply(id, outcome) => Some((id.0, outcome)),
                _ => None,
            })
            .collect()
    }

    /// The network log's entries so far.
    fn exchanges(&self) -> Vec<NetworkExchange> {
        let exchange = |effect: &Effect| match effect {
            Effect::Port(HostCall::Exchange(exchange)) => Some(exchange.clone()),
            _ => None,
        };
        self.effects.iter().filter_map(exchange).collect()
    }

    fn refusal(&self, id: u64) -> HostErrorName {
        let replies = self.replies();
        let Some((_, Err(error))) = replies.iter().find(|(i, _)| *i == id) else {
            panic!("call {id} wasn't refused: {replies:?}");
        };
        error.name
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ok(body: &[u8]) -> Result<HttpResponse, HttpError> {
    Ok(HttpResponse {
        status: 200,
        headers: vec![("content-type".into(), "text/plain".into())],
        body: body.to_vec(),
    })
}

#[test]
fn a_fetch_is_sent_with_its_request_and_answered_when_its_exchange_finishes() {
    let mut rig = Rig::new(hosts(&["api.example.com"]));
    let args = json!({
        "method": "POST",
        "url": "https://api.example.com/v1",
        "headers": [["content-type", "application/octet-stream"], ["x-name", "caf\u{e9}"]],
        "body": "AP8Q",
    });
    rig.call(1, HostApi::Fetch, args);
    assert!(
        rig.replies().is_empty(),
        "answered only when the exchange finishes"
    );
    let [sent] = rig.public.requests().try_into().unwrap();
    assert_eq!(
        (
            sent.method.as_str(),
            sent.url.as_str(),
            sent.body.as_slice()
        ),
        (
            "POST",
            "https://api.example.com/v1",
            [0, 255, 16].as_slice()
        )
    );
    assert_eq!(sent.headers[1], ("x-name".into(), "caf\u{e9}".into()));

    let response = HttpResponse {
        status: 201,
        headers: vec![("x-raw".into(), "\u{ff}\u{80}".into())],
        body: vec![0xC3, 0x28],
    };
    assert!(rig.respond(0, Ok(response)));
    let reply = json!({
        "url": "https://api.example.com/v1",
        "redirected": false,
        "status": 201,
        "headers": [["x-raw", "\u{ff}\u{80}"]],
        "body": "wyg=",
    });
    assert_eq!(rig.replies(), vec![(1, Ok(reply))]);
}

#[test]
fn a_fetch_with_arguments_that_are_not_a_request_is_a_type_error() {
    let mut rig = Rig::new(hosts(&["api.example.com"]));
    rig.call(1, HostApi::Fetch, Json::Null);
    let bad_body =
        json!({ "method": "GET", "url": "https://api.example.com/", "headers": [], "body": "%%" });
    rig.call(2, HostApi::Fetch, bad_body);
    assert_eq!(rig.refusal(1), HostErrorName::TypeError);
    assert_eq!(rig.refusal(2), HostErrorName::TypeError);
    assert!(rig.public.requests().is_empty());
}

#[test]
fn a_fetch_the_policy_refuses_is_answered_at_once_with_its_error() {
    let mut rig = Rig::new(hosts(&["api.example.com"]));
    rig.fetch(1, "https://elsewhere.example.com/");
    assert_eq!(rig.refusal(1), HostErrorName::NetworkBlockedError);
    rig.permissions.set_grants(PLUGIN, vec![]);
    rig.fetch(2, "https://api.example.com/");
    assert_eq!(rig.refusal(2), HostErrorName::PermissionDeniedError);
    assert!(rig.public.requests().is_empty());
}

#[test]
fn a_failed_exchange_rejects_as_adr_0010_maps_it() {
    let mut rig = Rig::new(hosts(&["api.example.com"]));
    rig.fetch(1, "https://api.example.com/");
    rig.fetch(2, "https://api.example.com/");
    rig.fetch(3, "https://api.example.com/");
    rig.respond(0, Err(HttpError::TimedOut));
    rig.respond(1, Err(HttpError::BodyTooLarge));
    let blocked = HttpError::Blocked {
        host: "api.example.com".into(),
        address: "10.0.0.1".parse().unwrap(),
    };
    rig.respond(2, Err(blocked));
    assert_eq!(rig.refusal(1), HostErrorName::TypeError);
    assert_eq!(rig.refusal(2), HostErrorName::TypeError);
    assert_eq!(rig.refusal(3), HostErrorName::NetworkBlockedError);
}

#[test]
fn aborting_a_fetch_before_its_reply_stops_the_exchange_and_settles_nothing() {
    let mut rig = Rig::new(hosts(&["api.example.com"]));
    rig.fetch(1, "https://api.example.com/");
    rig.call(2, HostApi::FetchAbort, json!(1));
    assert!(rig.public.is_aborted(0));
    assert!(
        !rig.respond(0, ok(b"late")),
        "an aborted exchange answers no one"
    );
    assert_eq!(rig.replies(), vec![(2, Ok(Json::Null))]);
}

#[test]
fn aborting_a_fetch_after_its_reply_or_one_never_made_does_nothing() {
    let mut rig = Rig::new(hosts(&["api.example.com"]));
    rig.fetch(1, "https://api.example.com/");
    rig.respond(0, ok(b"done"));
    rig.call(2, HostApi::FetchAbort, json!(1));
    rig.call(3, HostApi::FetchAbort, json!(99));
    let replies = rig.replies();
    assert_eq!(replies.len(), 3);
    assert!(replies[0].1.is_ok());
    assert_eq!(replies[1..], [(2, Ok(Json::Null)), (3, Ok(Json::Null))]);
}

#[test]
fn an_abort_that_names_no_call_is_a_type_error() {
    let mut rig = Rig::new(hosts(&["api.example.com"]));
    rig.call(1, HostApi::FetchAbort, json!("1"));
    assert_eq!(rig.refusal(1), HostErrorName::TypeError);
}

#[test]
fn unloading_stops_every_fetch_in_flight_and_answers_none() {
    let mut rig = Rig::new(hosts(&["api.example.com"]));
    for id in 1..=5 {
        rig.fetch(id, "https://api.example.com/");
    }
    assert_eq!(rig.public.requests().len(), 4, "the fifth waits for a slot");
    rig.life.stop(PLUGIN, &*rig.timers);
    rig.pump();
    assert!((0..4).all(|i| rig.public.is_aborted(i)));
    assert_eq!(
        rig.public.requests().len(),
        4,
        "the waiting one never starts"
    );
    assert!(rig.replies().is_empty());
    let logged: Vec<_> = rig
        .exchanges()
        .into_iter()
        .map(|e| (e.url, e.status, e.error))
        .collect();
    let aborted = (
        "https://api.example.com/".to_owned(),
        None,
        Some("AbortError".to_owned()),
    );
    assert_eq!(logged, vec![aborted; 5], "each, the waiting one too");
}

#[test]
fn developer_mode_fetches_localhost_through_the_localhost_client() {
    let mut rig = Rig::new(Scope {
        hosts: Vec::new(),
        developer: true,
    });
    rig.fetch(1, "http://localhost:5173/data");
    assert_eq!(rig.localhost.requests().len(), 1);
    assert!(rig.public.requests().is_empty());
    rig.localhost.respond(0, ok(b"local"));
    rig.pump();
    let replies = rig.replies();
    assert_eq!(replies[0].1.as_ref().unwrap()["body"], "bG9jYWw=");
}

#[test]
fn a_redirect_is_followed_before_the_fetch_answers() {
    let mut rig = Rig::new(hosts(&["api.example.com"]));
    rig.fetch(1, "https://api.example.com/old");
    let moved = HttpResponse {
        status: 302,
        headers: vec![("location".into(), "/new".into())],
        body: Vec::new(),
    };
    rig.respond(0, Ok(moved));
    assert!(rig.replies().is_empty(), "the redirect isn't the answer");
    assert_eq!(rig.public.requests()[1].url.path(), "/new");
    rig.respond(1, ok(b""));
    let replies = rig.replies();
    let (_, Ok(reply)) = &replies[0] else {
        panic!("{replies:?}")
    };
    assert_eq!(
        (&reply["url"], &reply["redirected"]),
        (&json!("https://api.example.com/new"), &json!(true))
    );
}

// ---- the network log (T-1106a) -------------------------------------------------------------------

#[test]
fn each_settled_refused_or_aborted_fetch_goes_to_the_network_log() {
    let mut rig = Rig::new(hosts(&["api.example.com"]));
    rig.fetch(1, "https://api.example.com/v1");
    rig.fetch(2, "http://api.example.com/plain");
    rig.fetch(3, "https://api.example.com/down");
    rig.fetch(4, "https://api.example.com/slow");
    rig.clock.advance(Duration::from_millis(250));
    rig.call(5, HostApi::FetchAbort, json!(4));
    rig.clock.advance(Duration::from_millis(50));
    rig.respond(0, ok(b"hi"));
    rig.respond(1, Err(HttpError::Failed("no route".into())));
    let entry = |url: &str, status: Option<u16>, error: Option<&str>, ms| NetworkExchange {
        plugin: PLUGIN.into(),
        method: "GET".into(),
        url: url.into(),
        status,
        error: error.map(Into::into),
        ms,
    };
    assert_eq!(
        rig.exchanges(),
        [
            entry(
                "http://api.example.com/plain",
                None,
                Some(
                    "`http://api.example.com/plain` is not https:; plugins may only fetch https: URLs"
                ),
                0,
            ),
            entry(
                "https://api.example.com/slow",
                None,
                Some("AbortError"),
                250
            ),
            entry("https://api.example.com/v1", Some(200), None, 300),
            entry(
                "https://api.example.com/down",
                None,
                Some("fetching `https://api.example.com/down` failed: no route"),
                300,
            ),
        ]
    );
}
