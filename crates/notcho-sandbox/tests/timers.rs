//! The event loop (spec §11.3, §13.2, ADR 0004): timers on the `Scheduler` port, microtasks and
//! promise jobs. Time is virtual, so a test moves it and wakes the sandbox, as the core does on
//! did-wake.

mod common;

use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, SystemTime};

use common::{call, load_job, next_failure, start, threw, wait};
use notcho_core::clock::{SystemClock, VirtualClock};
use notcho_sandbox::{
    FakeEngine, FakeJob, JobError, Outbound, QuickJsEngine, Sandbox, ThreadCpuClock,
};
use serde_json::Value as Json;

const MS: Duration = Duration::from_millis(1);

/// A real engine on a virtual clock, and that clock.
fn virtual_engine() -> (QuickJsEngine, Arc<VirtualClock>) {
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let engine = QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), clock.clone());
    (engine, clock)
}

/// Lets `by` pass and wakes the sandbox, then runs `check` and checks that `log` reads `want`. The
/// jobs run after every timer that fell due.
fn after(
    plugin: &dyn Sandbox,
    clock: &VirtualClock,
    by: Duration,
    want: &str,
) -> Result<(), JobError> {
    clock.advance(by);
    plugin.wake();
    assert_eq!(call(plugin, "check"), Ok(()), "after {by:?}");
    call(plugin, &format!("expect:{want}"))
}

/// A plugin that runs `body`, then exports `check`, which runs `globalThis.onCheck` if `body`
/// set it, and `expect:<log>` methods, which check the global `log` array `body` pushes to.
fn plugin_with(body: &str) -> String {
    format!(
        "const log = [];
         {body}
         export default new Proxy({{ check() {{ globalThis.onCheck?.(); }} }}, {{
           get(target, name) {{
             if (typeof name === 'string' && name.startsWith('expect:')) {{
               return () => {{
                 const want = name.slice(7);
                 if (log.join() !== want) throw new Error(`log is ${{log.join()}}, want ${{want}}`);
               }};
             }}
             return target[name];
           }},
         }});"
    )
}

/// Starts `body` on a virtual clock and expects it to load.
fn started(body: &str) -> (Box<dyn Sandbox>, Arc<VirtualClock>) {
    let (engine, clock) = virtual_engine();
    let (plugin, loaded, _) = start(&engine, &plugin_with(body));
    assert_eq!(loaded, Ok(()));
    (plugin, clock)
}

// ---- Ordering -------------------------------------------------------------------------------------

#[test]
fn a_zero_delay_timer_runs_as_the_next_task_after_microtasks() {
    let (plugin, clock) = started(
        "setTimeout(() => log.push('timer'), 0);
         queueMicrotask(() => log.push('microtask'));
         Promise.resolve().then(() => log.push('promise'));
         log.push('sync');",
    );
    assert_eq!(
        after(
            &*plugin,
            &clock,
            Duration::ZERO,
            "sync,microtask,promise,timer"
        ),
        Ok(())
    );
}

#[test]
fn timers_fire_by_deadline_then_creation_order() {
    let (plugin, clock) = started(
        "setTimeout(() => log.push('c30'), 30);
         setTimeout(() => log.push('a10'), 10);
         setTimeout(() => log.push('d20'), 20);
         setTimeout(() => log.push('b10'), 10);",
    );
    assert_eq!(after(&*plugin, &clock, 9 * MS, ""), Ok(()));
    assert_eq!(after(&*plugin, &clock, MS, "a10,b10"), Ok(()));
    assert_eq!(after(&*plugin, &clock, 20 * MS, "a10,b10,d20,c30"), Ok(()));
}

#[test]
fn a_timer_set_while_firing_waits_for_the_timers_already_due() {
    let (plugin, clock) = started(
        "setTimeout(() => { log.push('a'); setTimeout(() => log.push('new'), 0); }, 10);
         setTimeout(() => log.push('b'), 10);",
    );
    assert_eq!(after(&*plugin, &clock, 10 * MS, "a,b,new"), Ok(()));
}

#[test]
fn a_timer_due_during_sleep_fires_once_on_wake_and_a_missed_interval_fires_once() {
    let (plugin, clock) = started(
        "setTimeout(() => log.push('timeout'), 1000);
         setInterval(() => log.push('tick'), 100);",
    );
    assert_eq!(
        after(&*plugin, &clock, Duration::from_secs(60), "tick,timeout"),
        Ok(())
    );
    assert_eq!(
        after(&*plugin, &clock, 100 * MS, "tick,timeout,tick"),
        Ok(())
    );
}

#[test]
fn extra_arguments_reach_the_callback() {
    let (plugin, clock) = started("setTimeout((a, b) => log.push(a, b), 0, 'x', 2);");
    assert_eq!(after(&*plugin, &clock, Duration::ZERO, "x,2"), Ok(()));
}

#[test]
fn the_microtasks_a_timer_queues_run_in_its_job() {
    let (engine, clock) = virtual_engine();
    let (plugin, loaded, failures) = start(
        &engine,
        &plugin_with("setTimeout(() => queueMicrotask(() => { throw new Error('late'); }), 5);"),
    );
    assert_eq!(loaded, Ok(()));
    clock.advance(5 * MS);
    plugin.wake();
    assert_eq!(threw::<()>(Err(next_failure(&failures))), "Error: late");
}

// ---- Delays ---------------------------------------------------------------------------------------

#[test]
fn an_interval_under_16_ms_is_clamped_to_16_ms() {
    let (plugin, clock) = started(
        "setInterval(() => log.push('zero'), 0);
         setInterval(() => log.push('five'), 5);",
    );
    assert_eq!(after(&*plugin, &clock, 15 * MS, ""), Ok(()));
    assert_eq!(after(&*plugin, &clock, MS, "zero,five"), Ok(()));
    assert_eq!(
        after(&*plugin, &clock, 16 * MS, "zero,five,zero,five"),
        Ok(())
    );
}

/// Lets `by` pass, then gives the sandbox ten turns, enough for any chain of 0 ms timers that
/// many deep, and checks that `log` reads `want`.
fn settled(plugin: &dyn Sandbox, clock: &VirtualClock, by: Duration, want: &str) {
    clock.advance(by);
    for _ in 0..10 {
        assert_eq!(call(plugin, "check"), Ok(()));
    }
    assert_eq!(
        call(plugin, &format!("expect:{want}")),
        Ok(()),
        "after {by:?}"
    );
}

#[test]
fn timeouts_nested_more_than_5_deep_wait_at_least_4_ms() {
    let (plugin, clock) = started(
        "let n = 0;
         const next = () => { log.push(++n); if (n < 8) setTimeout(next, n === 7 ? 9 : 0); };
         setTimeout(next, 0);",
    );
    settled(&*plugin, &clock, Duration::ZERO, "1,2,3,4,5");
    settled(&*plugin, &clock, 3 * MS, "1,2,3,4,5");
    settled(&*plugin, &clock, MS, "1,2,3,4,5,6");
    settled(&*plugin, &clock, 4 * MS, "1,2,3,4,5,6,7");
    // A delay over 4 ms is kept.
    settled(&*plugin, &clock, 8 * MS, "1,2,3,4,5,6,7");
    settled(&*plugin, &clock, MS, "1,2,3,4,5,6,7,8");
}

#[test]
fn a_timeout_set_outside_a_timer_starts_a_new_nesting() {
    let (plugin, clock) = started(
        "let n = 0;
         const next = () => { log.push(++n); if (n < 6) setTimeout(next, 0); };
         setTimeout(next, 0);
         globalThis.onCheck = () => {
           if (n === 6 && !globalThis.again) { globalThis.again = true; setTimeout(() => log.push('call'), 0); }
         };",
    );
    settled(&*plugin, &clock, Duration::ZERO, "1,2,3,4,5");
    settled(&*plugin, &clock, 4 * MS, "1,2,3,4,5,6,call");
}

#[test]
fn odd_delays_mean_zero_and_numeric_strings_count() {
    let (plugin, clock) = started(
        "setTimeout(() => log.push('negative'), -5);
         setTimeout(() => log.push('nan'), NaN);
         setTimeout(() => log.push('missing'));
         setTimeout(() => log.push('infinite'), Infinity);
         setTimeout(() => log.push('text'), '10');",
    );
    assert_eq!(
        after(
            &*plugin,
            &clock,
            Duration::ZERO,
            "negative,nan,missing,infinite"
        ),
        Ok(())
    );
    assert_eq!(
        after(
            &*plugin,
            &clock,
            10 * MS,
            "negative,nan,missing,infinite,text"
        ),
        Ok(())
    );
}

#[test]
fn a_huge_delay_is_capped_at_the_largest_32_bit_delay() {
    let (plugin, clock) = started("setTimeout(() => log.push('late'), 1e300);");
    let longest = Duration::from_millis(2_147_483_647);
    assert_eq!(after(&*plugin, &clock, longest - MS, ""), Ok(()));
    assert_eq!(after(&*plugin, &clock, MS, "late"), Ok(()));
}

#[test]
fn bad_arguments_throw() {
    let (plugin, _clock) = started(
        "const attempt = (f) => { try { f(); } catch (e) { log.push(e.constructor.name); } };
         attempt(() => setTimeout('log.push(1)', 0));
         attempt(() => setInterval(undefined, 0));
         attempt(() => setTimeout(() => {}, Symbol()));
         attempt(() => setTimeout(() => {}, { valueOf() { throw new SyntaxError('mine'); } }));",
    );
    assert_eq!(
        call(&*plugin, "expect:TypeError,TypeError,TypeError,SyntaxError"),
        Ok(())
    );
}

// ---- Cancelling -----------------------------------------------------------------------------------

#[test]
fn cleared_timers_do_not_fire_and_either_clear_works_for_both() {
    let (plugin, clock) = started(
        "const a = setTimeout(() => log.push('a'), 10);
         const b = setInterval(() => log.push('b'), 20);
         const c = setTimeout(() => log.push('c'), 10);
         const d = setInterval(() => { log.push('d'); clearInterval(d); }, 20);
         clearTimeout(a);
         clearTimeout(b);
         clearInterval(c);",
    );
    assert_eq!(after(&*plugin, &clock, 100 * MS, "d"), Ok(()));
    assert_eq!(after(&*plugin, &clock, 100 * MS, "d"), Ok(()));
}

#[test]
fn clearing_an_invalid_id_does_nothing() {
    let (plugin, clock) = started(
        "const id = setTimeout(() => log.push('kept'), 10);
         for (const bad of [undefined, null, 0, -1, 1.5, NaN, 999, '1', String(id), {}, Symbol(), 10n]) {
           clearTimeout(bad);
           clearInterval(bad);
         }
         clearTimeout();
         clearTimeout(setTimeout(() => {}, 0));
         clearTimeout(id + 1);",
    );
    assert_eq!(after(&*plugin, &clock, 10 * MS, "kept"), Ok(()));
}

#[test]
fn ids_are_positive_and_never_reused() {
    let (plugin, _clock) = started(
        "const ids = [];
         for (let i = 0; i < 300; i++) { const id = setTimeout(() => {}, 0); ids.push(id); clearTimeout(id); }
         if (new Set(ids).size !== 300 || ids.some((id) => !Number.isInteger(id) || id < 1)) throw new Error('ids');",
    );
    assert_eq!(call(&*plugin, "check"), Ok(()));
}

// ---- The limit ------------------------------------------------------------------------------------

#[test]
fn the_101st_live_timer_throws() {
    let (plugin, clock) = started(
        "const ids = [];
         for (let i = 0; i < 50; i++) ids.push(setTimeout(() => {}, 10));
         for (let i = 0; i < 50; i++) ids.push(setInterval(() => {}, 1000));
         const over = (f) => { try { f(); log.push('set'); } catch (e) { log.push(String(e)); } };
         over(() => setTimeout(() => {}, 0));
         over(() => setInterval(() => {}, 0));
         clearTimeout(ids.pop());
         over(() => setInterval(() => {}, 1000));
         globalThis.onCheck = () => {
           for (let i = 0; i < 50; i++) setTimeout(() => {}, 1e6);
           over(() => setTimeout(() => {}, 0));
         };",
    );
    let limit = "RangeError: at most 100 timers can be live at once";
    assert_eq!(
        call(&*plugin, &format!("expect:{limit},{limit},set")),
        Ok(())
    );
    // Fired timeouts stop counting; intervals count until cleared.
    assert_eq!(
        after(
            &*plugin,
            &clock,
            10 * MS,
            &format!("{limit},{limit},set,{limit}")
        ),
        Ok(())
    );
}

#[test]
fn a_fired_timeout_frees_its_place_before_its_callback_runs() {
    let (plugin, clock) = started(
        "for (let i = 0; i < 99; i++) setInterval(() => {}, 1000);
         setTimeout(() => { setTimeout(() => log.push('again'), 0); }, 0);",
    );
    assert_eq!(after(&*plugin, &clock, Duration::ZERO, "again"), Ok(()));
}

// ---- Failures -------------------------------------------------------------------------------------

#[test]
fn a_failing_timer_is_reported_and_the_plugin_runs_on() {
    let (engine, clock) = virtual_engine();
    let (plugin, loaded, failures) = start(
        &engine,
        &plugin_with(
            "setInterval(() => { log.push('tick'); throw new Error('tock'); }, 20);
             setTimeout(() => { throw 42; }, 10);",
        ),
    );
    assert_eq!(loaded, Ok(()));
    clock.advance(20 * MS);
    plugin.wake();
    assert_eq!(next_failure(&failures), JobError::Threw("42".to_owned()));
    assert_eq!(
        next_failure(&failures),
        JobError::Threw("Error: tock".to_owned())
    );
    assert_eq!(after(&*plugin, &clock, 20 * MS, "tick,tick"), Ok(()));
    assert_eq!(
        next_failure(&failures),
        JobError::Threw("Error: tock".to_owned())
    );
}

#[test]
fn a_timer_that_spins_is_interrupted() {
    let (engine, clock) = virtual_engine();
    let (plugin, loaded, failures) = start(
        &engine,
        &plugin_with(
            "setTimeout(() => { for (;;) {} }, 1); setTimeout(() => log.push('next'), 1);",
        ),
    );
    assert_eq!(loaded, Ok(()));
    clock.advance(MS);
    plugin.wake();
    assert_eq!(next_failure(&failures), JobError::Interrupted);
    assert_eq!(after(&*plugin, &clock, Duration::ZERO, "next"), Ok(()));
}

#[test]
fn a_timer_that_runs_out_of_memory_stops_the_sandbox() {
    let (engine, clock) = virtual_engine();
    let (plugin, loaded, failures) = start(
        &engine,
        &plugin_with(
            "setTimeout(() => { globalThis.keep = 'x'.repeat(1e8); }, 1);
             setTimeout(() => log.push('never'), 1);",
        ),
    );
    assert_eq!(loaded, Ok(()));
    clock.advance(MS);
    plugin.wake();
    assert_eq!(next_failure(&failures), JobError::OutOfMemory);
    assert_eq!(call(&*plugin, "check"), Err(JobError::Crashed));
    assert_eq!(
        failures.recv_timeout(Duration::from_secs(5)),
        Err(RecvTimeoutError::Disconnected),
        "the sandbox stopped, and the other due timer never ran"
    );
}

#[test]
fn timers_are_cleared_on_unload() {
    let engine = QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), Arc::new(SystemClock));
    let (plugin, loaded, failures) = start(
        &engine,
        "setTimeout(() => { throw new Error('after unload'); }, 10_000); export default {};",
    );
    assert_eq!(loaded, Ok(()));
    drop(plugin);
    assert_eq!(
        failures.recv_timeout(Duration::from_secs(5)),
        Err(RecvTimeoutError::Disconnected),
        "the sandbox stopped without waiting for its timer"
    );
}

#[test]
fn the_default_engine_runs_timers_on_the_system_clock() {
    let (plugin, loaded, failures) = start(
        &QuickJsEngine::new(),
        "setTimeout(() => { throw new Error('fired'); }, 20); export default {};",
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(
        next_failure(&failures),
        JobError::Threw("Error: fired".to_owned())
    );
    drop(plugin);
}

// ---- The next deadline ---------------------------------------------------------------------------

/// The sandbox's next timer deadline, once the jobs before it and the timers due now have run.
fn next_deadline(plugin: &dyn Sandbox) -> Option<Duration> {
    let (tx, rx) = mpsc::channel();
    plugin.next_deadline(Box::new(move |deadline| _ = tx.send(deadline)));
    wait(&rx)
}

#[test]
fn without_timers_there_is_no_next_deadline() {
    let (plugin, _) = started("");
    assert_eq!(next_deadline(&*plugin), None);
}

#[test]
fn the_next_deadline_is_the_earliest_timer_on_the_clock() {
    let (plugin, clock) = started(
        "setTimeout(() => {}, 250);
         setTimeout(() => {}, 100);",
    );
    clock.advance(40 * MS);
    assert_eq!(next_deadline(&*plugin), Some(100 * MS));
}

// The sandbox's thread also catches up with the clock by itself, at the start of every turn, so
// these hold whichever of it and `next_deadline` sees the clock move first.

#[test]
fn timers_due_now_run_before_the_next_deadline_is_answered() {
    let (plugin, clock) = started("setTimeout(() => log.push('first'), 2e9);");
    clock.advance(2_000_000_000 * MS);
    assert_eq!(next_deadline(&*plugin), None);
    assert_eq!(call(&*plugin, "expect:first"), Ok(()));
}

#[test]
fn a_zero_ms_timer_a_due_timer_arms_is_due_now_not_run_in_the_same_pass() {
    // Each run arms the next at 0 ms: run in the same pass, catching up would never end.
    let (plugin, clock) = started(
        "setTimeout(function again() { log.push('run'); setTimeout(again, 0); }, 2e9);
         globalThis.onCheck = () => { if (log.length === 0) throw new Error('never ran'); };",
    );
    let due = 2_000_000_000 * MS;
    clock.advance(due);
    assert_eq!(next_deadline(&*plugin), Some(due), "the 0 ms timer is due");
    assert_eq!(call(&*plugin, "check"), Ok(()));
}

#[test]
fn an_interval_that_fires_is_next_due_a_period_later() {
    let (plugin, clock) = started("setInterval(() => log.push('tick'), 20);");
    clock.advance(25 * MS);
    assert_eq!(next_deadline(&*plugin), Some(45 * MS));
    assert_eq!(call(&*plugin, "expect:tick"), Ok(()));
}

#[test]
fn the_next_deadline_comes_after_the_jobs_sent_before_it() {
    let (plugin, _) = started("globalThis.onCheck = () => setTimeout(() => {}, 5);");
    let (answered, checked) = common::answered();
    plugin.call("check".to_owned(), Vec::new(), answered);
    assert_eq!(next_deadline(&*plugin), Some(5 * MS));
    assert_eq!(wait(&checked), Ok(Json::Null));
}

#[test]
fn a_stopped_sandbox_has_no_next_deadline() {
    let (engine, clock) = virtual_engine();
    let (plugin, loaded, failures) = start(
        &engine,
        &plugin_with(
            "setTimeout(() => { globalThis.keep = 'x'.repeat(1e8); }, 1);
             setTimeout(() => {}, 50);",
        ),
    );
    assert_eq!(loaded, Ok(()));
    clock.advance(MS);
    assert_eq!(next_deadline(&*plugin), None);
    assert_eq!(next_failure(&failures), JobError::OutOfMemory);
}

#[test]
fn a_sandbox_whose_load_failed_has_no_next_deadline() {
    let (engine, _) = virtual_engine();
    let (plugin, loaded, _) = start(&engine, "setTimeout(() => {}, 5); throw new Error('no');");
    assert!(loaded.is_err());
    assert_eq!(next_deadline(&*plugin), None);
}

// ---- The fake -------------------------------------------------------------------------------------

#[test]
fn the_fake_records_wakes_and_reports_scripted_failures() {
    let engine = FakeEngine::new([]);
    engine.send(Outbound::Failed(JobError::Interrupted)); // No sandbox to report to yet.
    let (plugin, loaded, failures) = start(&engine, "bundle");
    assert_eq!(loaded, Ok(()));
    plugin.wake();
    engine.send(Outbound::Failed(JobError::Interrupted));
    assert_eq!(next_failure(&failures), JobError::Interrupted);
    assert_eq!(engine.jobs(), [load_job("bundle", &[]), FakeJob::Wake]);
}
