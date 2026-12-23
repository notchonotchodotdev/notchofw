//! `console` (spec §11.3, §13.2, T-608): each line goes to the `Logger` with the plugin's id, long
//! lines are cut, and a plugin that logs too much is rate limited with a summary line.

mod common;

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use common::{PLUGIN_ID, call, load_of, start, start_loading, stopped, unlimited_cpu};
use notcho_core::clock::VirtualClock;
use notcho_core::log::{CapturedRecord, CapturingLogger, Level};
use notcho_sandbox::QuickJsEngine;

/// A sandbox engine whose logs land in the returned logger, on a clock the test moves.
fn engine() -> (QuickJsEngine, Arc<CapturingLogger>, Arc<VirtualClock>) {
    let logger = Arc::new(CapturingLogger::new(Level::Debug));
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let engine =
        QuickJsEngine::with_clocks(unlimited_cpu(), clock.clone()).with_logger(logger.clone());
    (engine, logger, clock)
}

/// Runs `body` as the plugin's `run` method and returns what it logged, as (level, message).
fn logs_of(body: &str) -> Vec<(Level, String)> {
    let (engine, logger, _) = engine();
    let (sandbox, loaded, sent) = start(
        &engine,
        &format!("export default {{ run() {{ {body} }} }};"),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "run"), Ok(()));
    drop(sandbox);
    stopped(&sent);
    logger
        .records()
        .into_iter()
        .map(|r| (r.level, r.message))
        .collect()
}

fn messages_of(body: &str) -> Vec<String> {
    logs_of(body)
        .into_iter()
        .map(|(_, message)| message)
        .collect()
}

#[test]
fn each_method_logs_at_its_level_with_the_plugin_id() {
    let (engine, logger, _) = engine();
    let bundle = "export default { run() {
        console.debug('d'); console.log('l'); console.info('i'); console.warn('w'); console.error('e');
    } };";
    let (sandbox, _, _) = start(&engine, bundle);
    assert_eq!(call(&*sandbox, "run"), Ok(()));
    let record = |level, message: &str| CapturedRecord {
        level,
        plugin: Some(PLUGIN_ID.to_owned()),
        message: message.to_owned(),
        fields: Vec::new(),
    };
    assert_eq!(
        logger.records(),
        [
            record(Level::Debug, "d"),
            record(Level::Info, "l"),
            record(Level::Info, "i"),
            record(Level::Warn, "w"),
            record(Level::Error, "e"),
        ]
    );
}

#[test]
fn arguments_are_joined_with_spaces_and_shown_readably() {
    assert_eq!(
        messages_of(
            "console.log('text', 1, true, null, undefined, 2n, Symbol('s'), function named() {}, () => {});
             console.log({ a: 1, b: 'two', c: [1, 'x'], d: { e: null } });
             console.log([]); console.log({}); console.log(); console.log(new TypeError('bad'));"
        ),
        [
            "text 1 true null undefined 2n Symbol(s) [Function named] [Function (anonymous)]",
            "{a: 1, b: \"two\", c: [1, \"x\"], d: {e: null}}",
            "[]",
            "{}",
            "",
            "TypeError: bad\n    at run (plugin.js:3:79)",
        ]
    );
}

#[test]
fn a_cyclic_object_is_logged_with_its_cycle_marked() {
    assert_eq!(
        messages_of("const a = { n: 1 }; a.self = a; a.list = [a]; console.log(a);"),
        ["{n: 1, self: [Circular], list: [[Circular]]}"]
    );
}

#[test]
fn a_value_seen_twice_without_a_cycle_is_shown_both_times() {
    assert_eq!(
        messages_of("const shared = { x: 1 }; console.log([shared, shared]);"),
        ["[{x: 1}, {x: 1}]"]
    );
}

#[test]
fn deep_nesting_is_cut_short() {
    assert_eq!(
        messages_of("console.log({ a: { b: { c: { d: { e: 1 } } } } }, [[[[[1]]]]]);"),
        ["{a: {b: {c: {d: [Object]}}}} [[[[[Array]]]]]"]
    );
}

#[test]
fn a_value_that_throws_while_shown_does_not_break_the_line() {
    assert_eq!(
        messages_of(
            "console.log('before', { get bad() { throw new Error('getter'); } }, 'after');"
        ),
        ["before [unprintable] after"]
    );
}

#[test]
fn a_huge_line_is_cut_and_says_how_much_was_cut() {
    let messages = messages_of("console.log('x'.repeat(100000));");
    assert_eq!(messages.len(), 1);
    assert_eq!(
        messages[0],
        format!("{}… (91808 more bytes)", "x".repeat(8192))
    );
}

#[test]
fn a_huge_line_is_cut_between_characters() {
    // 'é' is two bytes, so byte 8,192 falls inside one; the cut moves back to the boundary before it.
    let messages = messages_of("console.log('a' + 'é'.repeat(5000));");
    assert_eq!(
        messages[0],
        format!("a{}… (1810 more bytes)", "é".repeat(4095))
    );
}

#[test]
fn a_line_at_the_limit_is_kept_whole() {
    assert_eq!(
        messages_of("console.log('x'.repeat(8192));"),
        ["x".repeat(8192)]
    );
}

#[test]
fn ten_thousand_lines_a_second_are_dropped_with_a_summary() {
    let (engine, logger, clock) = engine();
    let bundle = "export default {
        flood() { for (let i = 0; i < 10000; i++) console.log('line', i); },
        after() { console.log('after'); },
    };";
    let (sandbox, _, _) = start(&engine, bundle);
    assert_eq!(call(&*sandbox, "flood"), Ok(()));
    assert_eq!(
        logger.records().len(),
        100,
        "only the first 100 lines of a second are kept"
    );
    assert_eq!(logger.records()[99].message, "line 99");

    clock.advance(Duration::from_millis(999));
    assert_eq!(call(&*sandbox, "after"), Ok(()));
    assert_eq!(logger.records().len(), 100, "still the same second");

    clock.advance(Duration::from_millis(1));
    assert_eq!(call(&*sandbox, "after"), Ok(()));
    let records = logger.records();
    let messages: Vec<_> = records[100..]
        .iter()
        .map(|r| (r.level, r.message.as_str()))
        .collect();
    assert_eq!(
        messages,
        [
            (
                Level::Warn,
                "dropped 9901 console lines: at most 100 a second are kept"
            ),
            (Level::Info, "after"),
        ]
    );
    assert_eq!(records[100].plugin.as_deref(), Some(PLUGIN_ID));
}

#[test]
fn lines_dropped_before_the_sandbox_stops_are_still_summarised() {
    assert_eq!(
        logs_of("for (let i = 0; i < 101; i++) console.log(i);").last(),
        Some(&(
            Level::Warn,
            "dropped 1 console lines: at most 100 a second are kept".to_owned()
        ))
    );
}

#[test]
fn a_quiet_plugin_gets_no_summary() {
    assert_eq!(messages_of("console.log('once');"), ["once"]);
}

#[test]
fn an_error_shows_with_its_stack() {
    assert_eq!(
        messages_of("const e = new RangeError('far');\nconsole.error('failed:', e);"),
        ["failed: RangeError: far\n    at run (plugin.js:1:40)"]
    );
}

#[test]
fn an_error_without_a_readable_stack_shows_as_text() {
    assert_eq!(
        messages_of(
            "const thrower = new Error('getter');
             Object.defineProperty(thrower, 'stack', { get() { throw new Error('stack'); } });
             const none = new Error('none');
             Object.defineProperty(none, 'stack', { value: undefined });
             const empty = new Error('empty');
             Object.defineProperty(empty, 'stack', { value: '' });
             console.log(thrower); console.log(none); console.log(empty);"
        ),
        ["Error: getter", "Error: none", "Error: empty"]
    );
}

#[test]
fn an_error_inside_a_cyclic_object_shows_as_text() {
    assert_eq!(
        messages_of("const o = { e: new Error('inner') }; o.self = o; console.log(o);"),
        ["{e: Error: inner, self: [Circular]}"]
    );
}

#[test]
fn a_huge_stack_is_cut_at_8_kb() {
    let messages = messages_of(
        "const e = new Error('deep');
         Object.defineProperty(e, 'stack', { value: '    at f (lib.js:1:1)\\n'.repeat(1000) });
         console.error(e);",
    );
    assert!(messages[0].starts_with("Error: deep\n    at f (lib.js:1:1)\n"));
    assert!(
        messages[0].ends_with("… (13819 more bytes)"),
        "{}",
        &messages[0][8000..]
    );
}

#[test]
fn with_a_source_map_a_logged_stack_shows_the_plugins_sources() {
    let (engine, logger, _) = engine();
    let mut load = load_of(
        "export default { run() { console.error(new Error('boom')); } };",
        &[],
    );
    // Line 1 of the bundle came from line 3 of `src/app.tsx`.
    load.source_map =
        Some(r#"{"version":3,"sources":["src/app.tsx"],"mappings":"AAEA"}"#.to_owned());
    let (sandbox, loaded, _) = start_loading(&engine, load);
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*sandbox, "run"), Ok(()));
    assert_eq!(
        logger.records()[0].message,
        "Error: boom\n    at run (src/app.tsx:3:1)"
    );
}

#[test]
fn maps_sets_and_dates_show_their_contents() {
    assert_eq!(
        messages_of(
            "const cyclic = new Map(); cyclic.set('self', cyclic);
             console.log(new Map([[1, 'a'], ['k', { x: 1 }]]), new Set([1, 's']), new Map(), new Set());
             console.log({ when: new Date(0), never: new Date(NaN) });
             console.log(cyclic, { a: { b: { c: { d: new Set([1]) } } } });"
        ),
        [
            "Map(2) {1 => \"a\", \"k\" => {x: 1}} Set(2) {1, \"s\"} Map(0) {} Set(0) {}",
            "{when: 1970-01-01T00:00:00.000Z, never: Invalid Date}",
            "Map(1) {\"self\" => [Circular]} {a: {b: {c: {d: [Set]}}}}",
        ]
    );
}
