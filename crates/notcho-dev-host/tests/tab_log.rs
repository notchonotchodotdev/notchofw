//! Plugin logs reach the simulator's tab as `plugin.log` (T-1114b), bounded like the console:
//! 100 lines a second per plugin, each cut to 8 KB.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use notcho_core::clock::VirtualClock;
use notcho_core::log::{CapturingLogger, Level, Logger, Record};
use notcho_core::sandbox::MAX_TEXT;
use notcho_dev_host::TabLogger;
use notcho_devserver::link::{Link, Peer};
use serde_json::{Value as Json, json};

#[derive(Clone, Default)]
struct Tab(Arc<Mutex<Vec<String>>>);

impl Peer for Tab {
    fn send(&self, text: String) {
        self.0.lock().unwrap().push(text);
    }
    fn close(&self, _: &str) {}
}

impl Tab {
    fn logs(&self) -> Vec<Json> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|text| serde_json::from_str::<Json>(text).unwrap())
            .filter(|envelope| envelope["type"] == "plugin.log")
            .map(|envelope| envelope["payload"].clone())
            .collect()
    }
}

struct Setup {
    logger: TabLogger,
    inner: Arc<CapturingLogger>,
    clock: Arc<VirtualClock>,
    tab: Tab,
}

fn setup() -> Setup {
    let inner = Arc::new(CapturingLogger::new(Level::Debug));
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let logger = TabLogger::new(inner.clone(), clock.clone());
    let link = Link::default();
    let tab = Tab::default();
    link.attach(Box::new(tab.clone()));
    logger.attach(Arc::new(link));
    Setup {
        logger,
        inner,
        clock,
        tab,
    }
}

fn log(logger: &TabLogger, level: Level, plugin: Option<&str>, message: &str) {
    logger.log(&Record {
        level,
        plugin,
        message,
        fields: &[],
    });
}

#[test]
fn a_plugins_records_reach_the_tab_and_every_record_the_inner_logger() {
    let s = setup();
    log(&s.logger, Level::Debug, Some("p"), "tick");
    log(&s.logger, Level::Error, Some("q"), "broke");
    log(&s.logger, Level::Info, None, "the core's own");
    assert_eq!(
        s.tab.logs(),
        [
            json!({ "plugin": "p", "level": "debug", "message": "tick" }),
            json!({ "plugin": "q", "level": "error", "message": "broke" }),
        ]
    );
    assert_eq!(s.inner.records().len(), 3);
}

#[test]
fn before_a_link_is_attached_records_go_only_to_the_inner_logger() {
    let inner = Arc::new(CapturingLogger::new(Level::Debug));
    let logger = TabLogger::new(
        inner.clone(),
        Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH)),
    );
    log(&logger, Level::Info, Some("p"), "early");
    assert_eq!(inner.records().len(), 1);
}

#[test]
fn a_long_line_is_cut_to_8_kb() {
    let s = setup();
    let long = "x".repeat(MAX_TEXT + 10);
    log(&s.logger, Level::Info, Some("p"), &long);
    let message = s.tab.logs()[0]["message"].as_str().unwrap().to_owned();
    assert!(
        message.starts_with(&"x".repeat(MAX_TEXT)),
        "kept the first 8 KB"
    );
    assert!(
        message.ends_with("… (10 more bytes)"),
        "{}",
        &message[MAX_TEXT..]
    );
    assert_eq!(
        s.inner.records()[0].message.len(),
        long.len(),
        "the terminal gets it all"
    );
}

#[test]
fn over_100_lines_a_second_per_plugin_are_dropped_and_counted_in_the_next_second() {
    let s = setup();
    for n in 0..103 {
        log(&s.logger, Level::Info, Some("p"), &n.to_string());
    }
    // Another plugin has its own share.
    log(&s.logger, Level::Info, Some("q"), "mine");
    let logs = s.tab.logs();
    assert_eq!(logs.len(), 101);
    assert_eq!(logs[99]["message"], "99");
    assert_eq!(logs[100]["plugin"], "q");
    assert_eq!(s.inner.records().len(), 104, "the terminal gets every line");

    // Still within the second: still dropped.
    s.clock.advance(Duration::from_millis(999));
    log(&s.logger, Level::Info, Some("p"), "late");
    assert_eq!(s.tab.logs().len(), 101);

    s.clock.advance(Duration::from_millis(1));
    log(&s.logger, Level::Info, Some("p"), "next second");
    let logs = s.tab.logs();
    assert_eq!(
        logs[101..],
        [
            json!({
                "plugin": "p", "level": "warn",
                "message": "dropped 4 log lines: at most 100 a second reach the simulator",
            }),
            json!({ "plugin": "p", "level": "info", "message": "next second" }),
        ]
    );
}

#[test]
fn a_second_with_nothing_dropped_sends_no_summary() {
    let s = setup();
    log(&s.logger, Level::Info, Some("p"), "a");
    s.clock.advance(Duration::from_secs(1));
    log(&s.logger, Level::Info, Some("p"), "b");
    let messages: Vec<_> = s.tab.logs().iter().map(|l| l["message"].clone()).collect();
    assert_eq!(messages, [json!("a"), json!("b")]);
}

#[test]
fn an_unload_sends_the_dropped_lines_summary_at_once_and_starts_afresh() {
    let s = setup();
    for n in 0..102 {
        log(&s.logger, Level::Info, Some("p"), &n.to_string());
    }
    s.logger.unloaded("q");
    assert_eq!(
        s.tab.logs().len(),
        100,
        "nothing of another plugin's to flush"
    );
    s.logger.unloaded("p");
    assert_eq!(
        s.tab.logs()[100],
        json!({
            "plugin": "p", "level": "warn",
            "message": "dropped 2 log lines: at most 100 a second reach the simulator",
        })
    );
    s.logger.unloaded("p");
    log(&s.logger, Level::Info, Some("p"), "reloaded");
    let logs = s.tab.logs();
    assert_eq!(
        logs.len(),
        102,
        "flushed once; the new run gets a fresh second"
    );
    assert_eq!(logs[101]["message"], "reloaded");
}

#[test]
fn an_unload_before_a_tab_attached_sends_nothing() {
    let inner = Arc::new(CapturingLogger::new(Level::Debug));
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    TabLogger::new(inner, clock).unloaded("p");
}
