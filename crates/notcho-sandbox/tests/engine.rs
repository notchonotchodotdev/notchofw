//! `ScriptEngine` port (spec §3.2, §13.2, ADR 0005): loading a plugin bundle and running jobs.

mod common;

use std::iter;
use std::sync::mpsc;
use std::thread;

use common::{answered, call, load, threw, wait};
use notcho_sandbox::{FakeEngine, FakeJob, JobError, QuickJsEngine, ScriptEngine};
use serde_json::Value as Json;

const PLUGIN: &str = "export default { onLoad() {} };";

// ---- Contract suite (Liskov): the real engine and the fake behave alike -------------------------

/// `engine` must load `good`, whose `grow` method runs out of memory, and fail to load `bad`.
fn contract(engine: &dyn ScriptEngine, good: &str, bad: &str) {
    let (plugin, loaded) = load(engine, good);
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*plugin, "onLoad"), Ok(()));
    plugin.wake(); // Nothing is due; the sandbox runs on.
    assert_eq!(call(&*plugin, "onLoad"), Ok(()));

    // Answers come once each, in the order the jobs were sent.
    let (tx, rx) = mpsc::channel();
    for i in 0..5 {
        let tx = tx.clone();
        plugin.call(
            "onLoad".to_owned(),
            Vec::new(),
            Box::new(move |outcome| tx.send((i, outcome)).expect("waiting")),
        );
    }
    drop(tx);
    let answers: Vec<_> = rx.iter().collect();
    assert_eq!(
        answers,
        (0..5).map(|i| (i, Ok(Json::Null))).collect::<Vec<_>>()
    );

    // Running out of memory stops the sandbox for good.
    assert_eq!(call(&*plugin, "grow"), Err(JobError::OutOfMemory));
    assert_eq!(call(&*plugin, "onLoad"), Err(JobError::Crashed));

    // So does a failed load.
    let (broken, loaded) = load(engine, bad);
    assert!(loaded.is_err());
    assert_eq!(call(&*broken, "onLoad"), Err(JobError::Crashed));
    assert_eq!(call(&*broken, "onLoad"), Err(JobError::Crashed));
}

#[test]
fn quickjs_passes_the_contract() {
    contract(
        &QuickJsEngine::new(),
        "export default { onLoad() {}, grow() { globalThis.keep = 'x'.repeat(1e8); } };",
        "export const notDefault = 1;",
    );
}

#[test]
fn fake_passes_the_contract() {
    let engine = FakeEngine::new(
        iter::repeat_n(Ok(Json::Null), 8)
            .chain([Err(JobError::OutOfMemory), Err(JobError::NoDefaultExport)]),
    );
    contract(&engine, "good", "bad");
    assert_eq!(
        engine.jobs().len(),
        11,
        "calls to a stopped sandbox never reach the script"
    );
}

// ---- The fake ------------------------------------------------------------------------------------

#[test]
fn fake_records_jobs_and_answers_ok_when_the_script_runs_out() {
    let engine = FakeEngine::new([Err(JobError::Threw("boom".to_owned()))]);
    let (plugin, loaded) = load(&engine, "bundle");
    assert!(loaded.is_err());
    assert_eq!(call(&*plugin, "onExpand"), Err(JobError::Crashed));

    let (plugin, loaded) = load(&engine, "again");
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*plugin, "onExpand"), Ok(()));
    assert_eq!(
        engine.jobs(),
        [
            FakeJob::Load("bundle".to_owned(), Vec::new()),
            FakeJob::Load("again".to_owned(), Vec::new()),
            FakeJob::Call("onExpand".to_owned(), Vec::new()),
        ]
    );
}

#[test]
fn a_failing_call_does_not_stop_the_sandbox() {
    let engine = FakeEngine::new([Ok(Json::Null), Err(JobError::Threw("x".to_owned()))]);
    let (plugin, _) = load(&engine, "bundle");
    assert!(call(&*plugin, "a").is_err());
    assert_eq!(call(&*plugin, "a"), Ok(()));

    let engine = QuickJsEngine::new();
    let (plugin, _) = load(&engine, "export default { a() { throw new Error('x'); } };");
    assert_eq!(threw(call(&*plugin, "a")), "Error: x");
    assert_eq!(threw(call(&*plugin, "a")), "Error: x");
}

// ---- Loading (edge cases from T-601) -------------------------------------------------------------

fn load_quickjs(bundle: &str) -> Result<(), JobError> {
    load(&QuickJsEngine::default(), bundle).1
}

#[test]
fn a_plugin_definition_loads() {
    assert_eq!(load_quickjs(PLUGIN), Ok(()));
    assert_eq!(load_quickjs("export default {};"), Ok(()));
}

#[test]
fn a_syntax_error_is_reported() {
    let message = threw(load_quickjs("export default {"));
    assert!(message.starts_with("SyntaxError: "), "{message}");
}

#[test]
fn a_module_without_a_default_export_is_refused() {
    assert_eq!(
        load_quickjs("export const plugin = {};"),
        Err(JobError::NoDefaultExport)
    );
    assert_eq!(load_quickjs(""), Err(JobError::NoDefaultExport));
}

#[test]
fn a_default_export_that_is_not_an_object_is_refused() {
    for value in [
        "42",
        "null",
        "undefined",
        "'plugin'",
        "[]",
        "() => ({})",
        "class {}",
    ] {
        assert_eq!(
            load_quickjs(&format!("export default {value};")),
            Err(JobError::NotAPluginDefinition),
            "{value}"
        );
    }
}

#[test]
fn an_exception_at_the_top_level_is_reported() {
    assert_eq!(
        threw(load_quickjs(
            "throw new TypeError('bad'); export default {};"
        )),
        "TypeError: bad"
    );
    assert_eq!(threw(load_quickjs("throw 42; export default {};")), "42");
}

#[test]
fn top_level_await_that_settles_while_loading_is_fine() {
    let bundle = "const value = await Promise.resolve(1).then((v) => v + 1);
        if (value !== 2) throw new Error('wrong');
        export default {};";
    assert_eq!(load_quickjs(bundle), Ok(()));
}

#[test]
fn top_level_await_that_never_settles_is_refused() {
    assert_eq!(
        load_quickjs("await new Promise(() => {}); export default {};"),
        Err(JobError::Unsettled)
    );
}

#[test]
fn top_level_await_that_rejects_is_reported() {
    assert_eq!(
        threw(load_quickjs(
            "await Promise.reject(new RangeError('no')); export default {};"
        )),
        "RangeError: no"
    );
}

#[test]
fn a_huge_module_loads() {
    let filler = "// padding padding padding padding padding padding padding padding padding\n";
    let bundle = format!(
        "{}const big = '{}';\nexport default {{ size: big.length }};",
        filler.repeat(5 * 1024 * 1024 / 2 / filler.len()),
        "x".repeat(5 * 1024 * 1024 / 2)
    );
    assert!(bundle.len() >= 5 * 1024 * 1024 - 1024);
    assert_eq!(load_quickjs(&bundle), Ok(()));
}

// ---- Jobs ----------------------------------------------------------------------------------------

#[test]
fn calls_run_methods_on_the_definition_in_order() {
    let engine = QuickJsEngine::new();
    let (plugin, _) = load(
        &engine,
        "let log = '';
         export default {
           a() { log += 'a'; },
           b() { log += 'b'; },
           check() { if (log !== 'ab') throw new Error(log); },
         };",
    );
    assert_eq!(call(&*plugin, "a"), Ok(()));
    assert_eq!(call(&*plugin, "b"), Ok(()));
    assert_eq!(call(&*plugin, "check"), Ok(()));
}

#[test]
fn a_method_the_plugin_does_not_define_is_a_no_op() {
    let (plugin, _) = load(&QuickJsEngine::new(), "export default {};");
    assert_eq!(call(&*plugin, "onExpand"), Ok(()));
}

#[test]
fn a_method_that_is_not_a_function_throws() {
    let (plugin, _) = load(&QuickJsEngine::new(), "export default { onExpand: 5 };");
    assert_eq!(
        threw(call(&*plugin, "onExpand")),
        "TypeError: onExpand is not a function"
    );
}

#[test]
fn a_call_runs_the_microtasks_it_queues() {
    let (plugin, _) = load(
        &QuickJsEngine::new(),
        "let done = false;
         export default {
           start() { Promise.resolve().then(() => { done = true; }); },
           check() { if (!done) throw new Error('microtask did not run'); },
         };",
    );
    assert_eq!(call(&*plugin, "start"), Ok(()));
    assert_eq!(call(&*plugin, "check"), Ok(()));
}

#[test]
fn each_plugin_has_its_own_thread_and_heap() {
    let engine = QuickJsEngine::new();
    let (a, _) = load(
        &engine,
        "globalThis.shared = 1; Object.prototype.polluted = 1; export default {};",
    );
    let (b, _) = load(
        &engine,
        "export default {
           check() { if ('shared' in globalThis || ({}).polluted) throw new Error('leak'); },
         };",
    );
    assert_eq!(call(&*b, "check"), Ok(()));

    // A plugin's jobs run on a thread other than the caller's.
    let caller = thread::current().id();
    let (tx, rx) = mpsc::channel();
    a.call(
        "anything".to_owned(),
        Vec::new(),
        Box::new(move |_| tx.send(thread::current().id()).expect("waiting")),
    );
    assert_ne!(rx.recv().expect("answered"), caller);
}

#[test]
fn the_sandbox_answers_queued_jobs_after_it_is_dropped() {
    let (plugin, _) = load(&QuickJsEngine::new(), PLUGIN);
    let (answered, rx) = answered();
    plugin.call("onLoad".to_owned(), Vec::new(), answered);
    drop(plugin);
    assert_eq!(wait(&rx), Ok(Json::Null));
}

#[test]
fn a_microtask_that_throws_fails_the_job_that_queued_it() {
    let (plugin, _) = load(
        &QuickJsEngine::new(),
        "export default { later() { queueMicrotask(() => { throw new Error('late'); }); } };",
    );
    assert_eq!(threw(call(&*plugin, "later")), "Error: late");
    assert_eq!(
        threw(load_quickjs(
            "queueMicrotask(() => { throw 1; }); export default {};"
        )),
        "1"
    );
}

#[test]
fn an_exception_that_cannot_be_shown_as_text_is_still_reported() {
    let bundle = "throw { toString() { throw new Error('nope'); } }; export default {};";
    assert_eq!(
        threw(load_quickjs(bundle)),
        "an exception that can't be shown as text"
    );
}

#[test]
fn a_throwing_getter_for_a_method_fails_the_call() {
    let (plugin, _) = load(
        &QuickJsEngine::new(),
        "export default { get onExpand() { throw new Error('getter'); } };",
    );
    assert_eq!(threw(call(&*plugin, "onExpand")), "Error: getter");
}
