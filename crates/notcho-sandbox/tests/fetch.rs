//! `fetch` over the bridge (spec §11.6, §13.3): the request leaves as a `fetch` host call, the
//! core's reply becomes a `Response`, its errors reject by name, and an abort rejects at once and
//! tells the core to stop the exchange.

mod common;

use std::sync::mpsc::{Receiver, TryRecvError};

use common::{answered, call_with, next_sent, start_declaring, threw, wait};
use notcho_protocol::bridge::{HostApi, HostError, HostErrorName};
use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission;
use notcho_sandbox::{JobError, Outbound, QuickJsEngine, Sandbox};
use serde_json::{Value as Json, json};

/// A plugin whose `run(name)` runs `steps[name]`, since there is no `eval`.
fn plugin(steps: &str) -> String {
    format!(
        "const steps = {{ {steps} }};
         export default {{ run(name, ...args) {{ return steps[name](...args); }} }};"
    )
}

fn started(steps: &str) -> (Box<dyn Sandbox>, Receiver<Outbound>) {
    let (sandbox, loaded, sent) = start_declaring(
        &QuickJsEngine::new(),
        &plugin(steps),
        &[Permission::Network],
    );
    assert_eq!(loaded, Ok(()));
    (sandbox, sent)
}

/// Starts `run(step)`, which must send a host call; returns the call and the run's answer.
fn run_until_call(
    sandbox: &dyn Sandbox,
    sent: &Receiver<Outbound>,
    step: &str,
) -> (RequestId, HostApi, Json, Receiver<Result<Json, JobError>>) {
    let (done, answer) = answered();
    sandbox.call("run".to_owned(), vec![json!(step)], done);
    let Outbound::Call { id, api, args } = next_sent(sent) else {
        panic!("want a host call")
    };
    (id, api, args, answer)
}

fn reply(url: &str, status: u16, headers: Json, body: &str) -> Json {
    json!({ "url": url, "redirected": false, "status": status, "headers": headers, "body": body })
}

#[test]
fn fetch_sends_the_request_and_resolves_with_the_response() {
    let (sandbox, sent) = started(
        "get: async () => {
           const r = await fetch('https://api.example.com/a?b=1', {
             method: 'post', headers: { 'X-A': '1' }, body: new Uint8Array([0, 255]),
           });
           const bytes = Array.from(new Uint8Array(await r.arrayBuffer()));
           return [r.ok, r.status, r.statusText, r.url, r.redirected, r.headers.get('x-raw'), bytes, r.bodyUsed,
                   r instanceof Response];
         }",
    );
    let (id, api, args, answer) = run_until_call(&*sandbox, &sent, "get");
    assert_eq!(api, HostApi::Fetch);
    assert_eq!(
        args,
        json!({
            "method": "POST",
            "url": "https://api.example.com/a?b=1",
            "headers": [["x-a", "1"]],
            "body": "AP8=",
        })
    );
    let mut response = reply(
        "https://api.example.com/final",
        201,
        json!([["x-raw", "\u{ff}\u{80}"]]),
        "wyg=",
    );
    response["redirected"] = json!(true);
    sandbox.reply(id, Ok(response));
    assert_eq!(
        wait(&answer),
        Ok(json!([
            true,
            201,
            "",
            "https://api.example.com/final",
            true,
            "\u{ff}\u{80}",
            [195, 40],
            true,
            true
        ]))
    );
}

#[test]
fn a_text_body_is_sent_as_utf8_with_its_content_type() {
    let (sandbox, sent) = started(
        "text: () => fetch('https://a.example/', { method: 'PUT', body: 'é' }),
         form: () => fetch('https://a.example/', { method: 'POST', body: new URLSearchParams({ q: 'a b' }) }),
         typed: () => fetch('https://a.example/', { method: 'POST', body: 'x', headers: { 'content-type': 'text/csv' } }),
         get: () => fetch(new URL('https://a.example/p')),",
    );
    let body = |step| {
        let (_, _, args, _) = run_until_call(&*sandbox, &sent, step);
        (
            args["headers"].clone(),
            args["body"].clone(),
            args["method"].clone(),
        )
    };
    assert_eq!(
        body("text"),
        (
            json!([["content-type", "text/plain;charset=UTF-8"]]),
            json!("w6k="),
            json!("PUT")
        )
    );
    assert_eq!(
        body("form"),
        (
            json!([[
                "content-type",
                "application/x-www-form-urlencoded;charset=UTF-8"
            ]]),
            json!("cT1hK2I="),
            json!("POST")
        )
    );
    assert_eq!(body("typed").0, json!([["content-type", "text/csv"]]));
    assert_eq!(body("get"), (json!([]), json!(""), json!("GET")));
}

#[test]
fn a_response_body_reads_as_text_or_json_once() {
    let (sandbox, sent) = started(
        "read: async () => {
           const r = await fetch('https://a.example/');
           const copy = r.clone();
           const text = await r.text();
           const again = await r.text().catch((e) => e.name);
           return [text, await copy.json(), again];
         },
         invalid: async () => (await fetch('https://a.example/')).text(),",
    );
    let (id, _, _, answer) = run_until_call(&*sandbox, &sent, "read");
    // `{"a":"é"}` as UTF-8.
    sandbox.reply(
        id,
        Ok(reply(
            "https://a.example/",
            200,
            json!([]),
            "eyJhIjoiw6kifQ==",
        )),
    );
    assert_eq!(
        wait(&answer),
        Ok(json!(["{\"a\":\"é\"}", { "a": "é" }, "TypeError"]))
    );

    let (id, _, _, answer) = run_until_call(&*sandbox, &sent, "invalid");
    sandbox.reply(id, Ok(reply("https://a.example/", 200, json!([]), "/w==")));
    assert_eq!(wait(&answer), Ok(json!("\u{fffd}")));
}

#[test]
fn the_cores_error_rejects_with_its_name() {
    let (sandbox, sent) = started("get: () => fetch('https://a.example/')");
    for name in [
        HostErrorName::NetworkBlockedError,
        HostErrorName::TypeError,
        HostErrorName::PermissionDeniedError,
    ] {
        let (id, _, _, answer) = run_until_call(&*sandbox, &sent, "get");
        let message = "refused".to_owned();
        sandbox.reply(id, Err(HostError { name, message }));
        assert_eq!(threw(wait(&answer)), format!("{}: refused", name.as_str()));
    }
}

#[test]
fn a_reply_that_is_not_a_response_rejects_with_a_type_error() {
    let (sandbox, sent) = started("get: () => fetch('https://a.example/')");
    let (id, _, _, answer) = run_until_call(&*sandbox, &sent, "get");
    sandbox.reply(id, Ok(reply("https://a.example/", 200, json!([]), "%%")));
    assert!(threw(wait(&answer)).starts_with("TypeError"));
}

#[test]
fn without_the_network_permission_fetch_rejects_and_sends_nothing() {
    let (sandbox, loaded, sent) = start_declaring(
        &QuickJsEngine::new(),
        &plugin("get: () => fetch('https://a.example/').catch((e) => e.name)"),
        &[],
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("get")]),
        Ok(json!("PermissionNotDeclaredError"))
    );
    assert_eq!(sent.try_recv().err(), Some(TryRecvError::Empty));
}

#[test]
fn an_invalid_request_rejects_and_sends_nothing() {
    let (sandbox, sent) = started(
        "relative: () => fetch('/api').catch((e) => e.name),
         body: () => fetch('https://a.example/', { body: 'x' }).catch((e) => e.name),
         method: () => fetch('https://a.example/', { method: 'G E T' }).catch((e) => e.name),
         signal: () => fetch('https://a.example/', { signal: {} }).catch((e) => e.name),
         none: () => fetch().catch((e) => e.name),",
    );
    for step in ["relative", "body", "method", "signal", "none"] {
        assert_eq!(
            call_with(&*sandbox, "run", vec![json!(step)]),
            Ok(json!("TypeError")),
            "{step}"
        );
    }
    assert_eq!(sent.try_recv().err(), Some(TryRecvError::Empty));
}

#[test]
fn aborting_rejects_at_once_and_tells_the_core_to_stop() {
    let (sandbox, sent) = started(
        "get: () => {
           const controller = new AbortController();
           const pending = fetch('https://a.example/', { signal: controller.signal });
           controller.abort();
           return pending.catch((e) => e.name);
         }",
    );
    let (id, api, _, answer) = run_until_call(&*sandbox, &sent, "get");
    assert_eq!(api, HostApi::Fetch);
    let Outbound::Call {
        id: abort,
        api,
        args,
    } = next_sent(&sent)
    else {
        panic!("want the abort")
    };
    assert_eq!((api, args), (HostApi::FetchAbort, json!(id.0)));
    assert_eq!(wait(&answer), Ok(json!("AbortError")));
    sandbox.reply(abort, Ok(Json::Null));
    sandbox.reply(id, Ok(reply("https://a.example/", 200, json!([]), "")));
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("get")]).map(drop),
        Ok(()),
        "the late reply was ignored and nothing failed"
    );
}

#[test]
fn an_aborted_signal_rejects_with_its_reason_and_sends_nothing() {
    let (sandbox, sent) = started(
        "get: () => fetch('https://a.example/', { signal: AbortSignal.abort('why') }).catch((e) => e)",
    );
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("get")]),
        Ok(json!("why"))
    );
    assert_eq!(sent.try_recv().err(), Some(TryRecvError::Empty));
}

#[test]
fn a_timeout_signal_rejects_with_a_timeout_error() {
    let (sandbox, sent) = started(
        "get: () => fetch('https://a.example/', { signal: AbortSignal.timeout(1) }).catch((e) => e.name)",
    );
    let (_, _, _, answer) = run_until_call(&*sandbox, &sent, "get");
    let Outbound::Call { api, .. } = next_sent(&sent) else {
        panic!("want the abort")
    };
    assert_eq!(api, HostApi::FetchAbort);
    assert_eq!(wait(&answer), Ok(json!("TimeoutError")));
}

#[test]
fn aborting_after_the_reply_does_nothing() {
    let (sandbox, sent) = started(
        "get: async () => {
           const controller = new AbortController();
           const r = await fetch('https://a.example/', { signal: controller.signal });
           controller.abort();
           return r.text();
         }",
    );
    let (id, _, _, answer) = run_until_call(&*sandbox, &sent, "get");
    sandbox.reply(id, Ok(reply("https://a.example/", 200, json!([]), "b2s=")));
    assert_eq!(wait(&answer), Ok(json!("ok")));
    assert_eq!(sent.try_recv().err(), Some(TryRecvError::Empty));
}

#[test]
fn any_status_the_network_returns_resolves_even_one_a_response_could_not_be_built_with() {
    let (sandbox, sent) = started(
        "get: async () => { const r = await fetch('https://a.example/'); return [r.status, r.ok, await r.text()]; }",
    );
    for (status, ok) in [(204, true), (304, false), (500, false), (101, false)] {
        let (id, _, _, answer) = run_until_call(&*sandbox, &sent, "get");
        sandbox.reply(id, Ok(reply("https://a.example/", status, json!([]), "")));
        assert_eq!(wait(&answer), Ok(json!([status, ok, ""])), "{status}");
    }
}

#[test]
fn a_load_that_fails_with_a_fetch_waiting_stops_cleanly() {
    let (_, loaded, sent) = start_declaring(
        &QuickJsEngine::new(),
        "fetch('https://a.example/'); throw new Error('no');",
        &[Permission::Network],
    );
    assert!(threw(loaded).starts_with("Error: no"));
    let Outbound::Call { api, .. } = next_sent(&sent) else {
        panic!("want the fetch")
    };
    assert_eq!(api, HostApi::Fetch);
}
