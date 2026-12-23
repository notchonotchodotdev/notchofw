//! The bridge (spec §5, §11.3, §13.1): calls in with JSON arguments, answered with what they
//! return or what their promise settles to; host calls out as messages with ids; frames out.

mod common;

use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use common::{
    answered, call, call_with, load_job, next_failure, next_sent, start, start_declaring, threw,
    wait,
};
use notcho_protocol::event::RequestId;
use notcho_protocol::permission::Permission;
use notcho_sandbox::{FakeEngine, FakeJob, HostError, JobError, Outbound, QuickJsEngine};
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
    let info = json!({ "generation": 2, "platform": "test" });
    assert_eq!(
        call_with(&*sandbox, "onLoad", vec![info]),
        Ok(json!(["function", 2]))
    );
    assert_eq!(
        next_sent(&sent),
        Outbound::Render(json!({ "revision": 1, "slots": { "expanded": null } }))
    );
    // Without info, or with info that isn't an object, onLoad still gets the bridge.
    for args in [vec![], vec![json!(5)]] {
        assert_eq!(
            call_with(&*sandbox, "onLoad", args),
            Ok(json!(["function", null]))
        );
        assert!(matches!(next_sent(&sent), Outbound::Render(_)));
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
    assert_eq!((api.as_str(), args), ("clipboard.readText", json!({})));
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
        name: "PermissionDeniedError".to_owned(),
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
    for (api, permission) in [
        ("storage.set", "storage"),
        ("notch.expand", "notch.alert"),
        ("fetch", "network"),
        ("clipboard.readText", "clipboard.read"),
        ("clipboard.writeText", "clipboard.write"),
        ("openUrl", "openUrl"),
    ] {
        let message = format!(
            "{api} needs the `{permission}` permission: add `{permission}` to permissions in notcho.json"
        );
        assert_eq!(
            call_with(&*sandbox, "run", vec![json!("try"), json!(api)]),
            Ok(json!(["PermissionNotDeclaredError", message]))
        );
    }
    // An API that needs no permission is sent.
    assert_eq!(
        call_with(
            &*sandbox,
            "run",
            vec![json!("try"), json!("notch.setActive")]
        ),
        Ok(json!("sent"))
    );
    assert!(matches!(next_sent(&sent), Outbound::Call { api, .. } if api == "notch.setActive"));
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
    let frame = Outbound::Render(json!({ "revision": 1 }));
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
