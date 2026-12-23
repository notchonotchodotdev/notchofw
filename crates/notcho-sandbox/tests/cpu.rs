//! CPU limit: 50 ms of thread CPU time per job, microtasks included, and 500 ms a second on
//! average; three strikes in a minute suspend the plugin (spec §13.2, ADR 0005).

mod common;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::{call, call_with, load};
use notcho_core::clock::VirtualClock;
use notcho_sandbox::{CpuClock, JobError, QuickJsEngine, Strikes, ThreadCpuClock};

const MS: Duration = Duration::from_millis(1);

const CPU_BUDGET: Duration = Duration::from_millis(50);

/// Answers reads from a script, then repeats the last value. Starts at zero; tests script the
/// reads before each job, once the previous one has answered, so the script never depends on how
/// often QuickJS polls.
struct ScriptedCpuClock(Mutex<VecDeque<Duration>>);

impl ScriptedCpuClock {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(VecDeque::from([Duration::ZERO]))))
    }

    fn script(&self, reads: impl IntoIterator<Item = Duration>) {
        *self.0.lock().expect("not poisoned") = reads.into_iter().collect();
    }
}

impl CpuClock for ScriptedCpuClock {
    fn thread_time(&self) -> Duration {
        let mut reads = self.0.lock().expect("not poisoned");
        if reads.len() > 1 {
            reads.pop_front().expect("not empty")
        } else {
            reads[0]
        }
    }
}

/// Runs long enough for QuickJS to poll the interrupt handler many times, then ends.
const BUSY: &str =
    "export default { work() { let n = 0; for (let i = 0; i < 2e6; i++) n += i; } };";

/// Calls `work` from [`BUSY`] with the job starting at `start` and every poll seeing `now`.
fn work(start: Duration, now: Duration) -> Result<(), JobError> {
    let clock = ScriptedCpuClock::new();
    let (plugin, loaded) = load(&QuickJsEngine::with_cpu_clock(clock.clone()), BUSY);
    assert_eq!(loaded, Ok(()));
    clock.script([start, now]);
    call(&*plugin, "work")
}

// ---- The budget's edge, on a scripted clock -------------------------------------------------------

#[test]
fn exactly_fifty_ms_is_within_the_budget() {
    assert_eq!(work(Duration::ZERO, 50 * MS), Ok(()));
}

#[test]
fn a_nanosecond_past_fifty_ms_is_interrupted() {
    assert_eq!(
        work(Duration::ZERO, 50 * MS + Duration::from_nanos(1)),
        Err(JobError::Interrupted)
    );
}

#[test]
fn the_budget_counts_from_the_start_of_each_job() {
    // Thread CPU time keeps growing over the plugin's life; only this job's share counts.
    assert_eq!(work(1000 * MS, 1050 * MS), Ok(()));
    assert_eq!(work(1000 * MS, 1051 * MS), Err(JobError::Interrupted));
}

#[test]
fn the_load_is_a_job_too() {
    let clock = ScriptedCpuClock::new();
    clock.script([Duration::ZERO, 51 * MS]);
    let (plugin, loaded) = load(
        &QuickJsEngine::with_cpu_clock(clock),
        "for (;;) {} export default {};",
    );
    assert_eq!(loaded, Err(JobError::Interrupted));
    assert_eq!(call(&*plugin, "work"), Err(JobError::Crashed));
}

#[test]
fn a_job_found_over_budget_when_it_ends_is_interrupted() {
    // QuickJS polls the interrupt handler only every 10,000 instructions, so a job of a few costly
    // builtins can end before a poll; the CPU it used is still charged.
    let clock = ScriptedCpuClock::new();
    let (plugin, _) = load(
        &QuickJsEngine::with_cpu_clock(clock.clone()),
        "export default { quick() {} };",
    );
    clock.script([Duration::ZERO, 50 * MS]);
    assert_eq!(call(&*plugin, "quick"), Ok(()));
    clock.script([50 * MS, 101 * MS]);
    assert_eq!(call(&*plugin, "quick"), Err(JobError::Interrupted));
}

#[test]
fn running_out_of_memory_outranks_running_over_budget() {
    let clock = ScriptedCpuClock::new();
    let (plugin, _) = load(
        &QuickJsEngine::with_cpu_clock(clock.clone()),
        "export default { grow() { 'x'.repeat(1e8); } };",
    );
    clock.script([Duration::ZERO, 60 * MS]);
    assert_eq!(call(&*plugin, "grow"), Err(JobError::OutOfMemory));
}

// ---- The budget per second, on a scripted clock --------------------------------------------------

/// A plugin on `cpu` and a virtual monotonic clock, whose `count` returns how often it ran.
fn counting(cpu: Arc<ScriptedCpuClock>) -> (Box<dyn notcho_sandbox::Sandbox>, Arc<VirtualClock>) {
    let clock = Arc::new(VirtualClock::new(std::time::SystemTime::UNIX_EPOCH));
    let (plugin, loaded) = load(
        &QuickJsEngine::with_clocks(cpu, clock.clone()),
        "let n = 0; export default { count() { return ++n; } };",
    );
    assert_eq!(loaded, Ok(()));
    (plugin, clock)
}

/// Calls `count` as a job that uses `used` of CPU time from `*now`, and moves `*now` on.
fn count(
    plugin: &dyn notcho_sandbox::Sandbox,
    cpu: &ScriptedCpuClock,
    now: &mut Duration,
    used: Duration,
) -> Result<serde_json::Value, JobError> {
    cpu.script([*now, *now + used]);
    *now += used;
    call_with(plugin, "count", Vec::new())
}

#[test]
fn a_plugin_may_bank_one_second_of_cpu_then_jobs_are_refused() {
    let cpu = ScriptedCpuClock::new();
    let (plugin, _) = counting(cpu.clone());
    let mut now = Duration::ZERO;
    for n in 1..=20 {
        assert_eq!(count(&*plugin, &cpu, &mut now, 50 * MS), Ok(n.into()));
    }
    // 1 s used, none earned back: the 21st job still runs, and takes the plugin over.
    assert_eq!(count(&*plugin, &cpu, &mut now, 50 * MS), Ok(21.into()));
    // Refused without running: a strike, and `count` doesn't move.
    assert_eq!(
        count(&*plugin, &cpu, &mut now, Duration::ZERO),
        Err(JobError::Interrupted)
    );
    assert_eq!(
        count(&*plugin, &cpu, &mut now, Duration::ZERO),
        Err(JobError::Interrupted)
    );
}

#[test]
fn the_budget_is_earned_back_at_500_ms_a_second() {
    let cpu = ScriptedCpuClock::new();
    let (plugin, clock) = counting(cpu.clone());
    let mut now = Duration::ZERO;
    for _ in 0..21 {
        assert!(count(&*plugin, &cpu, &mut now, 50 * MS).is_ok());
    }
    clock.advance(99 * MS); // Earns 49.5 ms: still 0.5 ms over.
    assert_eq!(
        count(&*plugin, &cpu, &mut now, Duration::ZERO),
        Err(JobError::Interrupted)
    );
    clock.advance(MS); // Earns the rest.
    assert_eq!(
        count(&*plugin, &cpu, &mut now, Duration::ZERO),
        Ok(22.into())
    );
}

#[test]
fn an_idle_plugin_banks_at_most_one_second() {
    let cpu = ScriptedCpuClock::new();
    let (plugin, clock) = counting(cpu.clone());
    clock.advance(Duration::from_secs(3600));
    let mut now = Duration::ZERO;
    for _ in 0..21 {
        assert!(count(&*plugin, &cpu, &mut now, 50 * MS).is_ok());
    }
    assert_eq!(
        count(&*plugin, &cpu, &mut now, Duration::ZERO),
        Err(JobError::Interrupted)
    );
}

#[test]
fn a_job_far_over_budget_keeps_the_plugin_refused_for_longer() {
    let cpu = ScriptedCpuClock::new();
    let (plugin, clock) = counting(cpu.clone());
    let mut now = Duration::ZERO;
    // A minute of CPU in one job: 59 s over the bank, earned back in 118 s.
    assert_eq!(
        count(&*plugin, &cpu, &mut now, Duration::from_secs(60)),
        Err(JobError::Interrupted)
    );
    clock.advance(Duration::from_secs(117));
    assert_eq!(
        count(&*plugin, &cpu, &mut now, Duration::ZERO),
        Err(JobError::Interrupted)
    );
    clock.advance(Duration::from_secs(1));
    assert_eq!(
        count(&*plugin, &cpu, &mut now, Duration::ZERO),
        Ok(2.into())
    );
}

// ---- Runaway code, on the real thread CPU clock ---------------------------------------------------

/// Loads `body` as a method and checks that calling it is interrupted, and that the plugin
/// still works afterwards.
fn interrupted(body: &str) {
    let (plugin, loaded) = load(
        &QuickJsEngine::new(),
        &format!(
            "let after = false;
             export default {{
               run() {{ {body} }},
               check() {{ if (after) throw new Error('code after the interrupt ran'); }},
             }};"
        ),
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*plugin, "run"), Err(JobError::Interrupted), "{body}");
    assert_eq!(call(&*plugin, "check"), Ok(()), "{body}");
}

#[test]
fn an_endless_loop_is_interrupted() {
    interrupted("while (true) {}");
}

#[test]
fn the_interrupt_cannot_be_caught() {
    interrupted("try { for (;;) {} } catch { after = true; }");
    interrupted("try { for (;;) {} } finally { after = true; }");
}

#[test]
fn an_endless_promise_chain_is_interrupted() {
    let (plugin, _) = load(
        &QuickJsEngine::new(),
        "export default {
           run() { const next = () => Promise.resolve().then(next); next(); },
           ping() {},
         };",
    );
    assert_eq!(call(&*plugin, "run"), Err(JobError::Interrupted));
    // QuickJS can't drop queued microtasks, so a chain that survives the interrupt runs on into
    // the next job, which may be interrupted too: another strike. Either way, the job answers.
    let next = call(&*plugin, "ping");
    assert!(
        matches!(next, Ok(()) | Err(JobError::Interrupted)),
        "{next:?}"
    );
}

#[test]
fn recursion_through_queue_microtask_is_interrupted() {
    interrupted("const again = () => queueMicrotask(again); again();");
}

#[test]
fn a_loop_inside_a_microtask_is_interrupted() {
    interrupted("queueMicrotask(() => { for (;;) {} });");
}

#[test]
fn an_await_loop_is_interrupted() {
    interrupted("(async () => { for (;;) await 0; })();");
}

#[test]
fn native_work_is_interrupted() {
    interrupted(
        "const a = Array.from({ length: 2e6 }, (_, i) => (i * 7919) % 2e6);
         for (;;) a.sort((x, y) => y - x);",
    );
    interrupted("for (;;) /(a+)+$/.test('a'.repeat(40) + 'b');");
}

/// The thread CPU clock, keeping the last time it read.
#[derive(Default)]
struct WatchedCpuClock(Mutex<Duration>);

impl CpuClock for WatchedCpuClock {
    fn thread_time(&self) -> Duration {
        let now = ThreadCpuClock.thread_time();
        *self.0.lock().expect("not poisoned") = now;
        now
    }
}

#[test]
fn a_loop_of_costly_builtins_is_interrupted_then_refused() {
    // Each stringify is long and polls the interrupt handler once, so the job runs far past its
    // 50 ms (110 s for an 8 MB string); what it used then keeps the plugin refused.
    let cpu = Arc::new(WatchedCpuClock::default());
    let (plugin, _) = load(
        &QuickJsEngine::with_cpu_clock(cpu.clone()),
        "const big = 'x'.repeat(1 << 18);
         export default { run() { for (;;) JSON.stringify(big); }, ping() {} };",
    );
    let before = *cpu.0.lock().expect("not poisoned");
    assert_eq!(call(&*plugin, "run"), Err(JobError::Interrupted));
    let used = *cpu.0.lock().expect("not poisoned") - before;
    assert!(
        used > 20 * CPU_BUDGET,
        "the job ran past its budget: {used:?}"
    );
    // Over the 1 s bank, with room for what the wall clock earned back meanwhile.
    if used > Duration::from_millis(1200) {
        assert_eq!(
            call(&*plugin, "ping"),
            Err(JobError::Interrupted),
            "{used:?}"
        );
    }
}

#[test]
fn a_zero_delay_timer_chain_runs_at_most_once_every_4_ms() {
    let (plugin, _) = load(
        &QuickJsEngine::new(),
        "let n = 0;
         const f = () => { n++; setTimeout(f, 0); };
         export default { start() { f(); }, count() { return n; } };",
    );
    let started = Instant::now();
    assert_eq!(call(&*plugin, "start"), Ok(()));
    thread::sleep(Duration::from_millis(200));
    let n = call_with(&*plugin, "count", Vec::new())
        .expect("answers")
        .as_u64()
        .expect("a count");
    let elapsed = u64::try_from(started.elapsed().as_millis()).expect("short");
    // Five nested timers at 0 ms, then at most one every 4 ms; unclamped, millions run.
    assert!(n <= 6 + elapsed / 4, "{n} timers in {elapsed} ms");
    assert!(n > 6, "the chain runs on: {n}");
}

#[test]
fn an_interrupt_stops_the_job_soon_after_the_budget() {
    let (plugin, _) = load(
        &QuickJsEngine::new(),
        "export default { run() { for (;;) {} } };",
    );
    let started = Instant::now();
    assert_eq!(call(&*plugin, "run"), Err(JobError::Interrupted));
    // Generous: a loaded CI machine may not run the thread all the time.
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

// ---- The thread CPU clock -------------------------------------------------------------------------

#[test]
fn thread_cpu_time_counts_work_not_waiting() {
    let clock = ThreadCpuClock;
    let start = clock.thread_time();
    thread::sleep(Duration::from_millis(100));
    let slept = clock.thread_time() - start;
    assert!(slept < Duration::from_millis(50), "sleeping used {slept:?}");

    let start = clock.thread_time();
    let busy = Instant::now();
    while busy.elapsed() < Duration::from_millis(30) {
        std::hint::black_box(0);
    }
    assert!(clock.thread_time() > start, "spinning used no CPU time");
}

#[test]
fn thread_cpu_time_is_per_thread() {
    let clock = ThreadCpuClock;
    let busy = Instant::now();
    while busy.elapsed() < Duration::from_millis(100) {
        std::hint::black_box(0);
    }
    let fresh = thread::spawn(move || clock.thread_time())
        .join()
        .expect("ran");
    assert!(
        fresh < Duration::from_millis(50),
        "a new thread starts near zero: {fresh:?}"
    );
}

// ---- Strikes --------------------------------------------------------------------------------------

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn three_strikes_within_a_minute_suspend() {
    let mut strikes = Strikes::default();
    assert!(!strikes.record(Duration::ZERO));
    assert!(!strikes.record(30 * SECOND));
    assert!(strikes.record(59 * SECOND));
}

#[test]
fn strikes_older_than_a_minute_are_forgotten() {
    let mut strikes = Strikes::default();
    assert!(!strikes.record(Duration::ZERO));
    assert!(!strikes.record(30 * SECOND));
    assert!(!strikes.record(61 * SECOND));
    assert!(
        strikes.record(62 * SECOND),
        "30 s, 61 s and 62 s are within a minute"
    );
}

#[test]
fn a_strike_exactly_a_minute_old_is_forgotten() {
    let mut strikes = Strikes::default();
    assert!(!strikes.record(Duration::ZERO));
    assert!(!strikes.record(SECOND));
    assert!(
        !strikes.record(60 * SECOND),
        "the strike at 0 s has just expired"
    );
    assert!(strikes.record(60 * SECOND + SECOND / 2));
}
