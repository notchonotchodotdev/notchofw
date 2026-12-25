//! `Date` reads the engine's wall clock (spec §8.2), so a test host's virtual clock is the time
//! plugins see; a `Date` built from a value is untouched.

mod common;

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{call, load};
use notcho_core::clock::VirtualClock;
use notcho_sandbox::{QuickJsEngine, Sandbox, ThreadCpuClock};

/// A plugin whose `check:<ms>` method throws unless `Date.now()`, `new Date()` and `Date()` all
/// read `ms`.
const READS_THE_CLOCK: &str = "
const eq = (actual, want, what) => { if (!Object.is(actual, want)) throw new Error(`${what}: got ${actual}, want ${want}`); };
export default new Proxy({}, {
  get(_, name) {
    if (typeof name !== 'string' || !name.startsWith('check:')) return undefined;
    const want = Number(name.slice(6));
    return () => {
      eq(Date.now(), want, 'Date.now()');
      eq(new Date().getTime(), want, 'new Date()');
      eq(Date(), new Date(want).toString(), 'Date()');
    };
  },
});";

fn on_wall(wall: SystemTime) -> (Box<dyn Sandbox>, Arc<VirtualClock>) {
    let clock = Arc::new(VirtualClock::new(wall));
    let engine = QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), clock.clone());
    let (plugin, loaded) = load(&engine, READS_THE_CLOCK);
    assert_eq!(loaded, Ok(()));
    (plugin, clock)
}

fn reads(plugin: &dyn Sandbox, ms: i64) {
    assert_eq!(call(plugin, &format!("check:{ms}")), Ok(()), "at {ms} ms");
}

#[test]
fn date_reads_the_engines_wall_clock_in_whole_ms() {
    let (plugin, _) = on_wall(UNIX_EPOCH + Duration::from_micros(1_234_567));
    reads(&*plugin, 1234);
}

#[test]
fn date_follows_the_wall_clock_when_it_jumps_back() {
    let (plugin, clock) = on_wall(UNIX_EPOCH + Duration::from_secs(10));
    reads(&*plugin, 10_000);
    clock.set_wall(UNIX_EPOCH + Duration::from_secs(5));
    reads(&*plugin, 5000);
}

#[test]
fn a_wall_clock_before_1970_reads_negative_rounded_down() {
    let (plugin, _) = on_wall(UNIX_EPOCH - Duration::from_micros(1500));
    reads(&*plugin, -2);
}

#[test]
fn date_from_a_value_and_the_date_api_are_untouched() {
    let bundle = "
const eq = (actual, want, what) => { if (!Object.is(actual, want)) throw new Error(`${what}: got ${actual}, want ${want}`); };
eq(new Date(42).getTime(), 42, 'new Date(ms)');
eq(new Date('1970-01-01T00:00:01Z').getTime(), 1000, 'new Date(text)');
eq(new Date(Date.UTC(2020, 0, 2)).toISOString(), '2020-01-02T00:00:00.000Z', 'Date.UTC');
eq(new Date(1970, 0, 1, 0, 0, 0, 5).getMilliseconds(), 5, 'new Date(parts)');
eq(Date.parse('1970-01-01T00:00:02Z'), 2000, 'Date.parse');
eq(new Date() instanceof Date, true, 'instanceof');
eq(Date.prototype.constructor, Date, 'constructor');
eq(Object.getPrototypeOf(new Date()), Date.prototype, 'prototype');
eq(Date.name, 'Date', 'name');
eq(Date.length, 7, 'length');
class Later extends Date { constructor() { super(); this.setTime(this.getTime() + 1); } }
eq(new Later().getTime(), 1001, 'a subclass reads the clock too');
eq(new Later() instanceof Later, true, 'a subclass is itself');
export default {};";
    let clock = Arc::new(VirtualClock::new(UNIX_EPOCH + Duration::from_secs(1)));
    let engine = QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), clock);
    assert_eq!(load(&engine, bundle).1, Ok(()));
}

#[test]
fn the_production_engine_reads_the_system_wall_clock() {
    let before = SystemTime::now();
    let (plugin, loaded) = load(
        &QuickJsEngine::new(),
        "export default { now() { return Date.now(); } };",
    );
    assert_eq!(loaded, Ok(()));
    let now = common::call_with(&*plugin, "now", Vec::new()).unwrap();
    let ms = |t: SystemTime| t.duration_since(UNIX_EPOCH).unwrap().as_millis() as f64;
    let now = now.as_f64().unwrap();
    assert!(
        ms(before) <= now && now <= ms(SystemTime::now()),
        "{now} is now"
    );
}

/// A plugin whose `check:<ms>` method throws unless `performance.now()` reads `ms`.
const READS_MONOTONIC: &str = "
export default new Proxy({}, {
  get(_, name) {
    if (typeof name !== 'string' || !name.startsWith('check:')) return undefined;
    const want = Number(name.slice(6));
    return () => { if (performance.now() !== want) throw new Error(`performance.now(): got ${performance.now()}, want ${want}`); };
  },
});";

#[test]
fn performance_now_counts_whole_ms_of_monotonic_time_since_the_plugin_started() {
    let clock = Arc::new(VirtualClock::new(UNIX_EPOCH + Duration::from_secs(100)));
    clock.advance(Duration::from_secs(7));
    let engine = QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), clock.clone());
    let (plugin, loaded) = load(&engine, READS_MONOTONIC);
    assert_eq!(loaded, Ok(()));
    reads_monotonic(&*plugin, 0);
    clock.advance(Duration::from_micros(1500));
    reads_monotonic(&*plugin, 1);
    clock.advance(Duration::from_micros(500));
    reads_monotonic(&*plugin, 2);
}

#[test]
fn performance_now_ignores_a_wall_clock_change() {
    let clock = Arc::new(VirtualClock::new(UNIX_EPOCH + Duration::from_secs(100)));
    let engine = QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), clock.clone());
    let (plugin, loaded) = load(&engine, READS_MONOTONIC);
    assert_eq!(loaded, Ok(()));
    clock.advance(Duration::from_secs(1));
    clock.set_wall(UNIX_EPOCH + Duration::from_secs(5));
    reads_monotonic(&*plugin, 1000);
    clock.set_wall(UNIX_EPOCH + Duration::from_secs(5000));
    reads_monotonic(&*plugin, 1000);
}

#[test]
fn performance_has_only_now() {
    let bundle = "
if (JSON.stringify(Object.keys(performance)) !== '[\"now\"]') throw new Error(Object.keys(performance).join());
if (Object.prototype.toString.call(performance) !== '[object Performance]') throw new Error('tag');
export default {};";
    assert_eq!(load(&QuickJsEngine::new(), bundle).1, Ok(()));
}

fn reads_monotonic(plugin: &dyn Sandbox, ms: u64) {
    assert_eq!(call(plugin, &format!("check:{ms}")), Ok(()), "at {ms} ms");
}
