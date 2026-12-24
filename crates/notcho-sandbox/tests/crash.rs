//! Crash isolation (spec §3 rule 5, §13.2, T-609): what a plugin throws, rejects or makes the
//! sandbox panic on is reported to the core; the sandbox, the host and other plugins carry on.

mod common;

use std::sync::Arc;
use std::sync::mpsc;

use common::{
    answered, call, call_with, next_failure, next_sent, start, stopped, threw, wait, without_stack,
};
use notcho_core::log::{Logger, Record};
use notcho_sandbox::{JobError, Outbound, QuickJsEngine, ThreadCpuClock};
use serde_json::{Value as Json, json};

/// What a sandbox sent until it stopped, after the test dropped it, without stacks.
fn sent_after_drop(
    sandbox: Box<dyn notcho_sandbox::Sandbox>,
    sent: &mpsc::Receiver<Outbound>,
) -> Vec<Outbound> {
    drop(sandbox);
    stopped(sent)
        .into_iter()
        .map(|message| match message {
            Outbound::Failed(error) => Outbound::Failed(without_stack(error)),
            other => other,
        })
        .collect()
}

// ---- Throws -------------------------------------------------------------------------------------

#[test]
fn a_throw_of_a_non_error_value_fails_the_call_and_the_sandbox_runs_on() {
    let engine = QuickJsEngine::new();
    let (sandbox, _, _) = start(
        &engine,
        "export default { run() { throw 42; }, ok() { return 1; } };",
    );
    assert_eq!(threw(call(&*sandbox, "run")), "42");
    assert_eq!(call_with(&*sandbox, "ok", vec![]), Ok(json!(1)));
}

#[test]
fn a_throw_in_on_unload_fails_that_call() {
    let engine = QuickJsEngine::new();
    let (sandbox, _, _) = start(
        &engine,
        "export default { onUnload() { throw new Error('bye'); } };",
    );
    assert_eq!(threw(call(&*sandbox, "onUnload")), "Error: bye");
}

#[test]
fn a_throw_in_an_effect_cleanup_run_by_a_timer_is_reported() {
    let engine = QuickJsEngine::new();
    let bundle = "export default { run() { setTimeout(() => { throw new Error('cleanup'); }); } };";
    let (sandbox, _, sent) = start(&engine, bundle);
    assert_eq!(call(&*sandbox, "run"), Ok(()));
    assert_eq!(
        next_failure(&sent),
        JobError::Threw("Error: cleanup".to_owned())
    );
}

#[test]
fn a_render_that_throws_in_a_deferred_flush_sends_no_frame_and_later_ones_still_render() {
    let engine = QuickJsEngine::new();
    let bundle = "let host; let broken = false;
        const flush = () => setTimeout(() => {
            if (broken) throw new Error('render');
            host.render({ revision: 2, slots: {} });
        });
        export default {
            onLoad(h) { host = h; host.render({ revision: 1, slots: {} }); },
            breakIt() { broken = true; flush(); },
            fix() { broken = false; flush(); },
        };";
    let (sandbox, _, sent) = start(&engine, bundle);
    assert_eq!(call(&*sandbox, "onLoad"), Ok(()));
    assert_eq!(
        next_sent(&sent),
        Outbound::render(json!({ "revision": 1, "slots": {} }))
    );
    assert_eq!(call(&*sandbox, "breakIt"), Ok(()));
    assert_eq!(
        next_failure(&sent),
        JobError::Threw("Error: render".to_owned())
    );
    assert_eq!(call(&*sandbox, "fix"), Ok(()));
    assert_eq!(
        next_sent(&sent),
        Outbound::render(json!({ "revision": 2, "slots": {} }))
    );
}

#[test]
fn other_plugins_carry_on_when_one_throws_or_runs_out_of_memory() {
    let engine = QuickJsEngine::new();
    let (healthy, _, _) = start(&engine, "export default { ok() { return 'fine'; } };");
    let (thrower, _, _) = start(
        &engine,
        "export default { run() { throw new Error('x'); } };",
    );
    let (hog, _, _) = start(
        &engine,
        "export default { run() { globalThis.keep = 'x'.repeat(1e8); } };",
    );
    assert!(call(&*thrower, "run").is_err());
    assert_eq!(call(&*hog, "run"), Err(JobError::OutOfMemory));
    assert_eq!(call_with(&*healthy, "ok", vec![]), Ok(json!("fine")));
}

#[test]
fn a_huge_thrown_text_is_cut_to_8_kb_in_the_sandbox() {
    let (sandbox, loaded, sent) = start(
        &QuickJsEngine::new(),
        "export default {
           call() { throw 'x'.repeat(1 << 20); },
           timer() { setTimeout(() => { throw new Error('y'.repeat(1 << 20)); }, 0); },
         };",
    );
    assert_eq!(loaded, Ok(()));
    let message = threw(call(&*sandbox, "call"));
    assert_eq!(
        message,
        format!("{}… ({} more bytes)", "x".repeat(8192), (1 << 20) - 8192)
    );
    assert_eq!(call(&*sandbox, "timer"), Ok(()));
    let JobError::Threw(message) = next_failure(&sent) else {
        panic!("want a throw")
    };
    assert!(message.len() < 8300, "{} bytes", message.len());
    assert!(message.starts_with("Error: yyy"), "{}", &message[..20]);
}

// ---- Unhandled rejections -----------------------------------------------------------------------

/// Calls `run` in a sandbox whose plugin is `bundle`, and returns its answer and what the sandbox
/// sent until it stopped.
fn run(bundle: &str) -> (Result<Json, JobError>, Vec<Outbound>) {
    let engine = QuickJsEngine::new();
    let (sandbox, loaded, sent) = start(&engine, bundle);
    assert_eq!(loaded, Ok(()));
    let answer = call_with(&*sandbox, "run", vec![]).map_err(without_stack);
    (answer, sent_after_drop(sandbox, &sent))
}

fn threw_message(text: &str) -> Outbound {
    Outbound::Failed(JobError::Threw(text.to_owned()))
}

#[test]
fn a_promise_rejected_with_no_handler_is_reported_after_the_call_answers() {
    assert_eq!(
        run("export default { run() { Promise.reject(new Error('lost')); return 1; } };"),
        (Ok(json!(1)), vec![threw_message("Error: lost")])
    );
}

#[test]
fn an_async_function_that_throws_unawaited_is_reported() {
    assert_eq!(
        run("const work = async () => { throw new TypeError('async'); };
             export default { run() { work(); } };"),
        (Ok(Json::Null), vec![threw_message("TypeError: async")])
    );
}

#[test]
fn a_rejection_handled_in_the_same_job_is_not_reported() {
    assert_eq!(
        run(
            "export default { run() { const p = Promise.reject(new Error('x')); p.catch(() => {}); } };"
        ),
        (Ok(Json::Null), vec![])
    );
}

#[test]
fn a_call_that_returns_a_rejected_promise_fails_that_call_only() {
    let (answer, sent) = run("export default { async run() { throw new Error('mine'); } };");
    assert_eq!(threw(answer), "Error: mine");
    assert_eq!(sent, []);
}

#[test]
fn a_rejection_with_null_is_a_plain_throw() {
    assert_eq!(
        run("export default { run() { Promise.reject(null); } };"),
        (Ok(Json::Null), vec![threw_message("null")])
    );
}

#[test]
fn every_unhandled_rejection_is_reported_in_order() {
    assert_eq!(
        run("export default { run() { Promise.reject(1); Promise.reject(2); } };"),
        (Ok(Json::Null), vec![threw_message("1"), threw_message("2")])
    );
}

#[test]
fn a_rejection_in_a_timer_is_reported() {
    let engine = QuickJsEngine::new();
    let bundle =
        "export default { run() { setTimeout(() => Promise.reject(new Error('later'))); } };";
    let (sandbox, _, sent) = start(&engine, bundle);
    assert_eq!(call(&*sandbox, "run"), Ok(()));
    assert_eq!(
        next_failure(&sent),
        JobError::Threw("Error: later".to_owned())
    );
}

#[test]
fn a_rejection_while_the_bundle_loads_is_reported_once_it_has_loaded() {
    let engine = QuickJsEngine::new();
    let (sandbox, loaded, sent) = start(
        &engine,
        "Promise.reject(new Error('top')); export default {};",
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(
        sent_after_drop(sandbox, &sent),
        [threw_message("Error: top")]
    );
}

#[test]
fn a_rejection_from_a_bundle_that_fails_to_load_is_not_reported() {
    let engine = QuickJsEngine::new();
    let (sandbox, loaded, sent) = start(
        &engine,
        "Promise.reject(new Error('x')); throw new Error('load');",
    );
    assert_eq!(threw(loaded), "Error: load");
    assert_eq!(sent_after_drop(sandbox, &sent), []);
}

#[test]
fn showing_a_rejection_reason_is_a_job_with_a_cpu_budget() {
    let engine = QuickJsEngine::with_cpu_clock(Arc::new(ThreadCpuClock));
    let bundle = "export default { run() { Promise.reject({ toString() { for (;;) {} } }); } };";
    let (sandbox, _, sent) = start(&engine, bundle);
    assert_eq!(call(&*sandbox, "run"), Ok(()));
    assert_eq!(next_failure(&sent), JobError::Interrupted);
}

// ---- Panics -------------------------------------------------------------------------------------

/// A logger that panics on the line "panic", standing in for a bug in the sandbox's own code.
struct PanickingLogger;

impl Logger for PanickingLogger {
    fn log(&self, record: &Record<'_>) {
        assert_ne!(record.message, "panic", "the logger broke");
    }
}

fn panicking_engine() -> QuickJsEngine {
    QuickJsEngine::new().with_logger(Arc::new(PanickingLogger))
}

#[test]
fn a_panic_in_a_call_stops_the_sandbox_and_is_reported_as_one() {
    let engine = panicking_engine();
    let bundle = "export default {
        wait() { return new Promise(() => {}); },
        run() { console.log('panic'); },
        ok() {},
    };";
    let (sandbox, _, sent) = start(&engine, bundle);
    let (waiting, waiting_rx) = answered();
    sandbox.call("wait".to_owned(), vec![], waiting);

    assert_eq!(call(&*sandbox, "run"), Err(JobError::Crashed));
    assert_eq!(wait(&waiting_rx), Err(JobError::Crashed));
    assert_eq!(next_failure(&sent), JobError::Panicked);
    assert_eq!(call(&*sandbox, "ok"), Err(JobError::Crashed));

    let (other, loaded, _) = start(&engine, "export default { ok() { return 2; } };");
    assert_eq!(loaded, Ok(()));
    assert_eq!(call_with(&*other, "ok", vec![]), Ok(json!(2)));
}

#[test]
fn a_panic_in_a_timer_is_reported() {
    let engine = panicking_engine();
    let bundle = "export default { run() { setTimeout(() => console.log('panic')); }, ok() {} };";
    let (sandbox, _, sent) = start(&engine, bundle);
    assert_eq!(call(&*sandbox, "run"), Ok(()));
    assert_eq!(next_failure(&sent), JobError::Panicked);
    assert_eq!(call(&*sandbox, "ok"), Err(JobError::Crashed));
}

#[test]
fn a_panic_while_loading_fails_the_load() {
    let engine = panicking_engine();
    let (sandbox, loaded, _) = start(&engine, "console.log('panic'); export default {};");
    assert_eq!(loaded, Err(JobError::Panicked));
    assert_eq!(call(&*sandbox, "ok"), Err(JobError::Crashed));
}

#[test]
fn a_panic_stops_the_sandbox_for_good() {
    assert!(JobError::Panicked.stops_sandbox());
}

#[test]
fn a_callback_that_panics_after_the_sandbox_stopped_leaves_its_thread_serving() {
    let engine = QuickJsEngine::new();
    let (sandbox, loaded, _) = start(&engine, "throw 1;");
    assert!(loaded.is_err());
    sandbox.call(
        "a".to_owned(),
        vec![],
        Box::new(|_| panic!("the core's callback broke")),
    );
    assert_eq!(call(&*sandbox, "b"), Err(JobError::Crashed));
}
