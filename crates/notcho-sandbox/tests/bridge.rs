//! The bridge (spec §5, §11.3, §13.1): calls in with JSON arguments, answered with what they
//! return or what their promise settles to; host calls out as messages with ids; frames out.

mod common;

use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use common::{
    answered, call, call_with, load_job, next_failure, next_sent, start, start_declaring, threw,
    wait, without_cpu_limit,
};
use notcho_protocol::bridge::{HostApi, HostError, HostErrorName, LoadInfo};
use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission;
use notcho_sandbox::{FakeEngine, FakeJob, JobError, Outbound, QuickJsEngine};
use serde_json::{Value as Json, json};

/// A plugin whose `onLoad` keeps the host, and whose `run(code)` runs `code` with `host` in
/// scope: code arrives as JSON text and is looked up in `steps`, since there is no `eval`.
fn plugin(steps: &str) -> String {
    format!(
        "let host;
         const steps = {{ {steps} }};
         export default {{
           onLoad(h) {{ host = h; }},
           run(name, ...args) {{ return steps[name](...args); }},
         }};"
    )
}

#[test]
fn calls_pass_json_arguments_and_answer_with_the_return_value() {
    let (sandbox, loaded, _) = start(
        &QuickJsEngine::new(),
        "export default {
           dispatch(event) { return event.handler === '1.2' && event.value === 0.5; },
           echo(...args) { return args; },
           nothing() {},
           fn() { return () => {}; },
         };",
    );
    assert_eq!(loaded, Ok(()));
    let event = json!({ "revision": 3, "handler": "1.2", "value": 0.5 });
    assert_eq!(
        call_with(&*sandbox, "dispatch", vec![event]),
        Ok(json!(true))
    );
    let args = vec![json!(null), json!("é"), json!([1, { "a": [] }])];
    assert_eq!(
        call_with(&*sandbox, "echo", args.clone()),
        Ok(Json::Array(args))
    );
    assert_eq!(call_with(&*sandbox, "nothing", vec![]), Ok(Json::Null));
    assert_eq!(call_with(&*sandbox, "fn", vec![]), Ok(Json::Null));
    assert_eq!(
        call_with(&*sandbox, "missing", vec![json!(1)]),
        Ok(Json::Null)
    );
}

#[test]
fn a_newer_cores_call_the_bundle_does_not_export_answers_null() {
    let corpus: Json = serde_json::from_str(include_str!(
        "../../notcho-protocol/tests/fixtures/future-host.json"
    ))
    .expect("the corpus is JSON");
    let (sandbox, loaded, sent) = start(&QuickJsEngine::new(), "export default { onExpand() {} };");
    assert_eq!(loaded, Ok(()));
    for call in corpus["calls"].as_array().expect("calls") {
        let method = call["method"].as_str().expect("a method");
        let args = call["args"].as_array().expect("args").clone();
        assert_eq!(
            call_with(&*sandbox, method, args),
            Ok(Json::Null),
            "{method}"
        );
    }
    assert!(sent.try_recv().is_err(), "nothing is sent");
}

#[test]
fn on_load_gets_the_load_info_with_the_bridge_added() {
    let (sandbox, loaded, sent) = start(
        &QuickJsEngine::new(),
        "export default {
           onLoad(host) {
             host.render({ revision: 1, slots: { expanded: null } });
             return [typeof host.call, host.generation ?? null];
           },
         };",
    );
    assert_eq!(loaded, Ok(()));
    let info = json!({ "generation": 2, "platform": "macos", "environment": "test" });
    assert_eq!(
        call_with(&*sandbox, "onLoad", vec![info]),
        Ok(json!(["function", 2]))
    );
    assert_eq!(
        next_sent(&sent),
        Outbound::render(json!({ "revision": 1, "slots": { "expanded": null } }))
    );
    // Without info, or with info that isn't an object, onLoad still gets the bridge.
    for args in [vec![], vec![json!(5)]] {
        assert_eq!(
            call_with(&*sandbox, "onLoad", args),
            Ok(json!(["function", null]))
        );
        assert!(matches!(next_sent(&sent), Outbound::Render { .. }));
    }
}

#[test]
fn a_call_that_returns_a_promise_is_answered_when_it_settles() {
    let (sandbox, loaded, sent) = start_declaring(
        &QuickJsEngine::new(),
        &plugin(
            "ask: async () => (await host.call('clipboard.readText', {})) + '!',
             fail: async () => { await host.call('openUrl', { url: 'https://a' }); },
             now: async () => 7,
             early: () => Promise.reject(new Error('early'))",
        ),
        &[Permission::ClipboardRead, Permission::OpenUrl],
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));

    let (ask, asked) = answered();
    sandbox.call("run".to_owned(), vec![json!("ask")], ask);
    let Outbound::Call { id, api, args } = next_sent(&sent) else {
        panic!("want a host call")
    };
    assert_eq!((api, args), (HostApi::ClipboardReadText, json!({})));
    assert_eq!(asked.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty));
    sandbox.reply(id, Ok(json!("copied")));
    assert_eq!(wait(&asked), Ok(json!("copied!")));

    let (fail, failed) = answered();
    sandbox.call("run".to_owned(), vec![json!("fail")], fail);
    let Outbound::Call { id: denied, .. } = next_sent(&sent) else {
        panic!("want a host call")
    };
    assert_ne!(denied, id, "every call has its own id");
    let error = HostError {
        name: HostErrorName::PermissionDeniedError,
        message: "the user denied openUrl".to_owned(),
    };
    sandbox.reply(denied, Err(error));
    assert_eq!(
        threw(wait(&failed)),
        "PermissionDeniedError: the user denied openUrl"
    );

    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("now")]),
        Ok(json!(7))
    );
    assert_eq!(
        threw(call_with(&*sandbox, "run", vec![json!("early")])),
        "Error: early"
    );
}

#[test]
fn a_call_with_an_undeclared_permission_throws_at_once() {
    let (sandbox, loaded, sent) = start_declaring(
        &QuickJsEngine::new(),
        &plugin(
            "try: (api) => {
               try { host.call(api, {}); } catch (e) { return [e.name, e.message]; }
               return 'sent';
             }",
        ),
        &[],
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    for &api in HostApi::ALL {
        let outcome = call_with(&*sandbox, "run", vec![json!("try"), json!(api.name())]);
        match api.permission() {
            Some(permission) => {
                let (name, permission) = (api.name(), permission.as_str());
                let message = format!(
                    "{name} needs the `{permission}` permission: add `{permission}` to permissions in notcho.json"
                );
                assert_eq!(outcome, Ok(json!(["PermissionNotDeclaredError", message])));
            }
            // An API that needs no permission is sent.
            None => {
                assert_eq!(outcome, Ok(json!("sent")), "{api:?}");
                assert!(
                    matches!(next_sent(&sent), Outbound::Call { api: sent, .. } if sent == api)
                );
            }
        }
    }
}

#[test]
fn a_call_to_an_unknown_api_throws_a_type_error_and_nothing_is_sent() {
    let (sandbox, loaded, sent) = start_declaring(
        &QuickJsEngine::new(),
        &plugin(
            "try: (api) => {
               try { host.call(api, {}); } catch (e) { return [e instanceof TypeError, e.message]; }
               return 'sent';
             }",
        ),
        &[Permission::Storage],
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    // Storage reads come from the snapshot, so `storage.get` is no host API either.
    for api in ["nope", "storage.get", "", "Fetch", "notch.setBadge"] {
        assert_eq!(
            call_with(&*sandbox, "run", vec![json!("try"), json!(api)]),
            Ok(json!([true, format!("{api} is not a host API")])),
            "{api}"
        );
    }
    drop(sandbox);
    assert_eq!(
        sent.recv_timeout(Duration::from_secs(5)),
        Err(RecvTimeoutError::Disconnected)
    );
}

#[test]
fn every_host_error_rejects_with_its_name() {
    let (sandbox, loaded, sent) = start(
        &QuickJsEngine::new(),
        &plugin(
            "ask: () => host.call('notch.setActive', true).catch((e) => [e.name, e.message, e instanceof Error])",
        ),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    for name in [
        HostErrorName::PermissionNotDeclaredError,
        HostErrorName::PermissionDeniedError,
        HostErrorName::GestureRequiredError,
        HostErrorName::NetworkBlockedError,
        HostErrorName::StorageQuotaError,
        HostErrorName::TypeError,
    ] {
        let (ask, asked) = answered();
        sandbox.call("run".to_owned(), vec![json!("ask")], ask);
        let Outbound::Call { id, .. } = next_sent(&sent) else {
            panic!("want a host call")
        };
        let message = "why".to_owned();
        sandbox.reply(id, Err(HostError { name, message }));
        assert_eq!(wait(&asked), Ok(json!([name.as_str(), "why", true])));
    }
}

/// The load info of spec §11.2, as the core sends it.
fn load_info() -> LoadInfo {
    serde_json::from_value(json!({
        "plugin": { "id": "dev.notcho.test", "version": "1.0.0" },
        "hostVersion": "1.0.0",
        "platform": "macos", "environment": "test",
        "features": ["haptics"],
        "generation": 2,
        "storage": null,
        "granted": [],
        "preferences": {},
        "state": "compact",
        "display": {
            "id": "built-in",
            "bounds": { "x": 0.0, "y": 0.0, "width": 1512.0, "height": 982.0 },
            "scale": 2.0,
            "notch": null,
            "menuBarHeight": 32.0,
            "isBuiltin": true,
        },
    }))
    .expect("valid load info")
}

#[test]
fn on_load_passes_the_load_info_as_data_with_the_bridge_added() {
    let (sandbox, loaded, _sent) = start(
        &QuickJsEngine::new(),
        "export default {
           onLoad(host) {
             const { render, call, plural, ...info } = host;
             return [typeof render, typeof call, info, typeof plural];
           },
         };",
    );
    assert_eq!(loaded, Ok(()));
    let info = load_info();
    let (on_load, rx) = answered();
    sandbox.on_load(&info, on_load);
    let Ok(Json::Array(got)) = wait(&rx) else {
        panic!("want what onLoad returned")
    };
    assert_eq!(got[..2], [json!("function"), json!("function")]);
    assert_eq!(got[3], json!("function"));
    let got: LoadInfo = serde_json::from_value(got[2].clone()).expect("the plugin got load info");
    assert_eq!(got, info);

    let engine = FakeEngine::default();
    let (fake, loaded, _) = start(&engine, "bundle");
    assert_eq!(loaded, Ok(()));
    let (on_load, rx) = answered();
    fake.on_load(&info, on_load);
    assert_eq!(wait(&rx), Ok(Json::Null));
    let want = serde_json::to_value(&info).expect("load info is JSON");
    assert_eq!(
        engine.jobs()[1],
        FakeJob::Call("onLoad".to_owned(), vec![want])
    );
}

#[test]
fn plural_gives_a_numbers_cldr_category_in_a_language_and_other_for_what_it_cant_read() {
    let (sandbox, loaded, _sent) = start(
        &QuickJsEngine::new(),
        "export default {
           onLoad(host) {
             return [
               host.plural('en', 1), host.plural('en', 2), host.plural('ar', 3), host.plural('fr', 1.5),
               host.plural('en', 'one'), host.plural(1, 1), host.plural('en'), host.plural('en', NaN),
             ];
           },
         };",
    );
    assert_eq!(loaded, Ok(()));
    let (on_load, rx) = answered();
    sandbox.on_load(&load_info(), on_load);
    assert_eq!(
        wait(&rx),
        Ok(json!([
            "one", "other", "few", "one", "other", "other", "other", "other"
        ]))
    );
}

#[test]
fn arguments_that_are_not_json_throw_and_nothing_is_sent() {
    let (sandbox, loaded, sent) = start(
        &QuickJsEngine::new(),
        &plugin(
            "try: (kind) => {
               const cyclic = {}; cyclic.self = cyclic;
               const values = { undefined: undefined, fn: () => {}, symbol: Symbol(), bigint: 1n, cycle: cyclic };
               const out = [];
               for (const send of [(v) => host.call('notch.setActive', v), (v) => host.render(v)]) {
                 try { send(values[kind]); out.push('sent'); } catch (e) { out.push(e.name); }
               }
               return out;
             }",
        ),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    for kind in ["undefined", "fn", "symbol", "bigint", "cycle"] {
        assert_eq!(
            call_with(&*sandbox, "run", vec![json!("try"), json!(kind)]),
            Ok(json!(["TypeError", "TypeError"])),
            "{kind}"
        );
    }
    drop(sandbox);
    assert_eq!(
        sent.recv_timeout(Duration::from_secs(5)),
        Err(RecvTimeoutError::Disconnected)
    );
}

#[test]
fn arguments_are_read_once() {
    let (sandbox, loaded, sent) = start(
        &QuickJsEngine::new(),
        &plugin(
            "go: () => {
               let reads = 0;
               const args = { get value() { reads += 1; return reads === 1 ? 'first' : 'later'; } };
               host.call('notch.setActive', args);
               return reads;
             }",
        ),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    assert_eq!(call_with(&*sandbox, "run", vec![json!("go")]), Ok(json!(1)));
    assert!(matches!(
        next_sent(&sent),
        Outbound::Call { args, .. } if args == json!({ "value": "first" })
    ));
}

#[test]
fn replies_nobody_waits_for_are_ignored() {
    let (sandbox, loaded, sent) = start(
        &QuickJsEngine::new(),
        &plugin("ask: () => host.call('notch.setActive', true)"),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    sandbox.reply(RequestId(99), Ok(json!(1)));
    let (ask, asked) = answered();
    sandbox.call("run".to_owned(), vec![json!("ask")], ask);
    let Outbound::Call { id, .. } = next_sent(&sent) else {
        panic!("want a host call")
    };
    sandbox.reply(id, Ok(json!("once")));
    sandbox.reply(id, Ok(json!("twice")));
    assert_eq!(wait(&asked), Ok(json!("once")));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
}

#[test]
fn a_reply_after_the_sandbox_stopped_is_ignored_and_waiting_calls_crash() {
    let (sandbox, loaded, sent) = start(
        &QuickJsEngine::new(),
        &plugin(
            "ask: () => host.call('notch.setActive', true),
             grow: () => { globalThis.keep = 'x'.repeat(1e8); }",
        ),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    let (ask, asked) = answered();
    sandbox.call("run".to_owned(), vec![json!("ask")], ask);
    let Outbound::Call { id, .. } = next_sent(&sent) else {
        panic!("want a host call")
    };
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("grow")]),
        Err(JobError::OutOfMemory)
    );
    assert_eq!(wait(&asked), Err(JobError::Crashed));
    sandbox.reply(id, Ok(json!(1)));
    assert_eq!(call(&*sandbox, "onLoad"), Err(JobError::Crashed));
}

#[test]
fn a_call_still_waiting_when_the_sandbox_is_dropped_is_answered_as_crashed() {
    let (sandbox, loaded, _sent) = start(
        &QuickJsEngine::new(),
        "export default { forever() { return new Promise(() => {}); } };",
    );
    assert_eq!(loaded, Ok(()));
    let (forever, rx) = answered();
    sandbox.call("forever".to_owned(), vec![], forever);
    drop(sandbox);
    assert_eq!(wait(&rx), Err(JobError::Crashed));
}

#[test]
fn a_reply_whose_continuation_throws_is_reported() {
    let (sandbox, loaded, sent) = start(
        &QuickJsEngine::new(),
        &plugin(
            "ask: () => { host.call('notch.setActive', true).then(() => queueMicrotask(() => { throw new Error('then'); })); }",
        ),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("ask")]),
        Ok(Json::Null)
    );
    let Outbound::Call { id, .. } = next_sent(&sent) else {
        panic!("want a host call")
    };
    sandbox.reply(id, Ok(Json::Null));
    assert_eq!(
        next_failure(&sent),
        JobError::Threw("Error: then".to_owned())
    );
}

#[test]
fn a_promise_whose_value_cannot_be_read_fails_its_call() {
    let (sandbox, loaded, _sent) = start(
        &QuickJsEngine::new(),
        "let release;
         export default {
           later() { return new Promise((resolve) => { release = resolve; }); },
           release() { release({ toJSON() { throw new Error('toJSON'); } }); },
         };",
    );
    assert_eq!(loaded, Ok(()));
    let (later, rx) = answered();
    sandbox.call("later".to_owned(), vec![], later);
    assert_eq!(call(&*sandbox, "release"), Ok(()));
    assert_eq!(threw(wait(&rx)), "Error: toJSON");
}

#[test]
fn the_fake_records_replies_and_sends_what_it_is_told() {
    let engine = FakeEngine::new([Ok(Json::Null), Ok(json!(true))]);
    let (sandbox, loaded, sent) = start_declaring(&engine, "bundle", &[Permission::Storage]);
    assert_eq!(loaded, Ok(()));
    assert_eq!(
        call_with(&*sandbox, "dispatch", vec![json!(1)]),
        Ok(json!(true))
    );
    let reply = Ok(json!("value"));
    sandbox.reply(RequestId(4), reply.clone());
    let frame = Outbound::render(json!({ "revision": 1 }));
    engine.send(frame.clone());
    assert_eq!(next_sent(&sent), frame);
    assert_eq!(
        engine.jobs(),
        [
            load_job("bundle", &[Permission::Storage]),
            FakeJob::Call("dispatch".to_owned(), vec![json!(1)]),
            FakeJob::Reply(RequestId(4), reply),
        ]
    );
}

#[test]
fn json_nested_more_than_128_levels_deep_is_refused() {
    let (sandbox, loaded, _sent) = start(
        &QuickJsEngine::new(),
        &plugin(
            "deep: (levels) => {
               let frame = 0;
               for (let i = 0; i < levels; i++) frame = [frame];
               try { host.render(frame); return 'sent'; } catch (e) { return e.name; }
             }",
        ),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("deep"), json!(100)]),
        Ok(json!("sent"))
    );
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("deep"), json!(200)]),
        Ok(json!("TypeError"))
    );
}

/// A plugin whose `run('sized', api, bytes)` sends, through `render` (`api` null) or `call`, a
/// value whose JSON is `bytes` long, padded with `é` (two bytes in UTF-8) where it can, and
/// answers `sent` or the name of what it threw.
fn sizing_plugin() -> String {
    plugin(
        "sized: (api, bytes) => {
           const make = (pad) => (api ? [pad] : { revision: 1, slots: { expanded: pad } });
           const left = bytes - JSON.stringify(make('')).length;
           const pad = 'é'.repeat(Math.floor(left / 2)) + 'x'.repeat(left % 2);
           try {
             if (api) host.call(api, make(pad)); else host.render(make(pad));
             return 'sent';
           } catch (e) { return e.name + ': ' + e.message; }
         }",
    )
}

#[test]
fn a_frame_over_256_kb_of_json_is_refused_before_it_leaves() {
    let (sandbox, loaded, sent) = start(&without_cpu_limit(), &sizing_plugin());
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    let at = |bytes: usize| {
        call_with(
            &*sandbox,
            "run",
            vec![json!("sized"), Json::Null, json!(bytes)],
        )
    };
    assert_eq!(at(262_144), Ok(json!("sent")));
    let Outbound::Render { frame, .. } = next_sent(&sent) else {
        panic!("want a frame")
    };
    assert_eq!(frame.to_string().len(), 262_144);
    assert_eq!(
        at(262_145),
        Ok(json!(
            "TypeError: render takes at most 262144 bytes of JSON, not 262145"
        ))
    );
    assert_eq!(
        sent.recv_timeout(Duration::from_millis(100)),
        Err(RecvTimeoutError::Timeout)
    );
}

#[test]
fn host_call_arguments_over_4_mb_of_json_are_refused_before_they_leave() {
    let (sandbox, loaded, sent) = start_declaring(
        &without_cpu_limit(),
        &sizing_plugin(),
        &[Permission::Storage],
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    let at = |bytes: usize| {
        call_with(
            &*sandbox,
            "run",
            vec![json!("sized"), json!("storage.set"), json!(bytes)],
        )
    };
    let limit = 4 * 1024 * 1024;
    assert_eq!(at(limit), Ok(json!("sent")));
    let Outbound::Call { args, .. } = next_sent(&sent) else {
        panic!("want a host call")
    };
    assert_eq!(args.to_string().len(), limit);
    assert_eq!(
        at(limit + 1),
        Ok(json!(format!(
            "TypeError: storage.set takes at most {limit} bytes of JSON, not {}",
            limit + 1
        )))
    );
    assert_eq!(
        sent.recv_timeout(Duration::from_millis(100)),
        Err(RecvTimeoutError::Timeout)
    );
}

#[test]
fn at_most_256_host_calls_wait_at_once() {
    let (sandbox, loaded, sent) = start(
        &QuickJsEngine::new(),
        &plugin(
            "flood: (n) => {
               try { for (let i = 0; i < n; i++) host.call('notch.setActive', true); return 'sent'; }
               catch (e) { return e.name + ': ' + e.message; }
             }",
        ),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("flood"), json!(256)]),
        Ok(json!("sent"))
    );
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("flood"), json!(1)]),
        Ok(json!("RangeError: at most 256 host calls can wait at once"))
    );
    let Outbound::Call { id, .. } = next_sent(&sent) else {
        panic!("want a host call")
    };
    sandbox.reply(id, Ok(Json::Null));
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("flood"), json!(1)]),
        Ok(json!("sent"))
    );
}

#[test]
fn host_calls_waiting_at_once_take_at_most_16_mb_of_arguments_together() {
    let (sandbox, loaded, sent) = start_declaring(
        &without_cpu_limit(),
        &sizing_plugin(),
        &[Permission::Storage],
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    let at = |bytes: usize| {
        call_with(
            &*sandbox,
            "run",
            vec![json!("sized"), json!("storage.set"), json!(bytes)],
        )
    };
    let message = 4 * 1024 * 1024;
    for _ in 0..3 {
        assert_eq!(at(message), Ok(json!("sent")));
    }
    // `[""]`, the smallest argument here, is 4 bytes.
    assert_eq!(at(message - 4), Ok(json!("sent")), "4 bytes left");
    let refused = "RangeError: host calls waiting at once take at most 16777216 bytes of JSON";
    assert_eq!(at(5), Ok(json!(refused)));
    let ids: Vec<RequestId> = (0..4)
        .map(|_| match next_sent(&sent) {
            Outbound::Call { id, .. } => id,
            other => panic!("want a host call, not {other:?}"),
        })
        .collect();
    assert_eq!(at(4), Ok(json!("sent")), "the last 4 bytes");
    let _ = next_sent(&sent);
    sandbox.reply(ids[0], Ok(Json::Null));
    assert_eq!(at(message), Ok(json!("sent")), "a reply frees its bytes");
    assert_eq!(at(4), Ok(json!(refused)));
}

#[test]
fn an_aborted_fetch_frees_its_bytes() {
    let (sandbox, loaded, _sent) = start_declaring(
        &without_cpu_limit(),
        &plugin(
            "aborted: (n) => {
               const body = 'x'.repeat(3 * 1024 * 1024 - 1000); // About 4 MB of base64.
               try {
                 for (let i = 0; i < n; i++) {
                   const c = new AbortController();
                   fetch('https://a.example/', { method: 'POST', body, signal: c.signal }).catch(() => {});
                   c.abort();
                 }
                 return 'sent';
               } catch (e) { return e.name + ': ' + e.message; }
             }",
        ),
        &[Permission::Network],
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("aborted"), json!(8)]),
        Ok(json!("sent")),
        "32 MB sent, never more than 4 MB waiting"
    );
}

#[test]
fn a_call_answer_over_4_mb_of_json_is_a_throw() {
    let (sandbox, loaded, _sent) = start(
        &without_cpu_limit(),
        "export default {
           sized(bytes) { return 'x'.repeat(bytes - 2); },
           async later(bytes) { return 'x'.repeat(bytes - 2); },
         };",
    );
    assert_eq!(loaded, Ok(()));
    let limit = 4 * 1024 * 1024;
    for method in ["sized", "later"] {
        let answer = call_with(&*sandbox, method, vec![json!(limit)]).expect("fits");
        assert_eq!(answer.to_string().len(), limit, "{method}");
        let message = threw(call_with(&*sandbox, method, vec![json!(limit + 1)]));
        assert!(
            message.starts_with(&format!(
                "TypeError: a call's answer takes at most {limit} bytes of JSON, not {}",
                limit + 1
            )),
            "{method}: {message}"
        );
    }
}

/// A string too big for the plugin's 64 MB heap.
fn huge() -> Json {
    Json::String("x".repeat(70 * 1024 * 1024))
}

#[test]
fn an_argument_too_big_for_the_heap_stops_the_sandbox() {
    let (sandbox, loaded, _sent) = start(&QuickJsEngine::new(), "export default { take() {} };");
    assert_eq!(loaded, Ok(()));
    assert_eq!(
        call_with(&*sandbox, "take", vec![huge()]),
        Err(JobError::OutOfMemory)
    );
    assert_eq!(call(&*sandbox, "take"), Err(JobError::Crashed));
}

#[test]
fn a_reply_too_big_for_the_heap_stops_the_sandbox() {
    let (sandbox, loaded, sent) = start(
        &QuickJsEngine::new(),
        &plugin("ask: () => { host.call('notch.setActive', true); }"),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    assert_eq!(
        call_with(&*sandbox, "run", vec![json!("ask")]),
        Ok(Json::Null)
    );
    let Outbound::Call { id, .. } = next_sent(&sent) else {
        panic!("want a host call")
    };
    sandbox.reply(id, Ok(huge()));
    assert_eq!(next_sent(&sent), Outbound::Failed(JobError::OutOfMemory));
    assert_eq!(call(&*sandbox, "onLoad"), Err(JobError::Crashed));
}

#[test]
fn a_settled_value_that_runs_out_of_memory_stops_the_sandbox() {
    let (sandbox, loaded, _sent) = start(
        &QuickJsEngine::new(),
        "const releases = [];
         export default {
           later() { return new Promise((resolve) => releases.push(resolve)); },
           release() {
             for (const resolve of releases) resolve({ toJSON() { globalThis.keep = 'x'.repeat(1e8); } });
           },
         };",
    );
    assert_eq!(loaded, Ok(()));
    let (first, first_rx) = answered();
    sandbox.call("later".to_owned(), vec![], first);
    let (second, second_rx) = answered();
    sandbox.call("later".to_owned(), vec![], second);
    assert_eq!(call(&*sandbox, "release"), Ok(()));
    assert_eq!(wait(&first_rx), Err(JobError::OutOfMemory));
    assert_eq!(wait(&second_rx), Err(JobError::Crashed));
}

#[test]
fn a_return_value_that_cannot_be_read_fails_its_call() {
    let (sandbox, loaded, _sent) = start(
        &QuickJsEngine::new(),
        "export default { bad() { return { toJSON() { throw new Error('toJSON'); } }; } };",
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(threw(call_with(&*sandbox, "bad", vec![])), "Error: toJSON");
}
