//! Logger port (spec §3.2): the `tracing` adapter and the capturing fake pass one contract.

use std::sync::{Arc, Mutex};

use notcho_core::log::{CapturingLogger, Level, Logger, Record, TracingLogger};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record as SpanRecord};
use tracing::{Event, Metadata, Subscriber};

fn is_port<T: Send + Sync + ?Sized>() {}

/// One record as `LEVEL plugin message fields`, the form both loggers are compared in.
fn line(level: &str, plugin: Option<&str>, message: &str, fields: &str) -> String {
    format!("{level} {} {message} {fields}", plugin.unwrap_or("-"))
}

/// Contract every `Logger` meets; `logged` returns what reached the output, as `line`s.
fn contract(logger: &dyn Logger, logged: impl Fn() -> Vec<String>) {
    let fields = [("url", "https://a.dev"), ("status", "503")];
    logger.log(&Record {
        level: Level::Error,
        plugin: Some("dev.a.timer"),
        message: "fetch failed",
        fields: &fields,
    });
    logger.log(&Record {
        level: Level::Info,
        plugin: None,
        message: "core up",
        fields: &[],
    });
    logger.log(&Record {
        level: Level::Debug,
        plugin: Some("dev.a.timer"),
        message: "dropped",
        fields: &[],
    });
    assert_eq!(
        logged(),
        [
            line(
                "ERROR",
                Some("dev.a.timer"),
                "fetch failed",
                &format!("{fields:?}")
            ),
            line("INFO", None, "core up", "[]"),
        ]
    );
}

#[test]
fn the_port_is_send_and_sync() {
    is_port::<dyn Logger>();
}

#[test]
fn levels_are_ordered_by_severity() {
    assert!(Level::Debug < Level::Info && Level::Info < Level::Warn && Level::Warn < Level::Error);
}

#[test]
fn capturing_logger_meets_the_contract() {
    let logger = CapturingLogger::new(Level::Info);
    contract(&logger, || {
        logger
            .records()
            .iter()
            .map(|r| {
                let fields: Vec<(&str, &str)> = r
                    .fields
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                line(
                    &format!("{:?}", r.level).to_uppercase(),
                    r.plugin.as_deref(),
                    &r.message,
                    &format!("{fields:?}"),
                )
            })
            .collect()
    });
}

#[test]
fn tracing_logger_meets_the_contract() {
    let sink = Sink::default();
    let lines = sink.0.clone();
    tracing::subscriber::with_default(sink, || {
        contract(&TracingLogger::new(Level::Info), || {
            lines.lock().unwrap().clone()
        });
    });
}

#[test]
fn every_level_passes_a_debug_filter() {
    let logger = CapturingLogger::new(Level::Debug);
    for level in [Level::Debug, Level::Info, Level::Warn, Level::Error] {
        logger.log(&Record {
            level,
            plugin: None,
            message: "m",
            fields: &[],
        });
    }
    let levels: Vec<Level> = logger.records().iter().map(|r| r.level).collect();
    assert_eq!(
        levels,
        [Level::Debug, Level::Info, Level::Warn, Level::Error]
    );
}

#[test]
fn a_warn_filter_keeps_warn_and_error_only() {
    let sink = Sink::default();
    let lines = sink.0.clone();
    tracing::subscriber::with_default(sink, || {
        let logger = TracingLogger::new(Level::Warn);
        for level in [Level::Debug, Level::Info, Level::Warn, Level::Error] {
            logger.log(&Record {
                level,
                plugin: None,
                message: "m",
                fields: &[],
            });
        }
    });
    assert_eq!(
        *lines.lock().unwrap(),
        [
            line("WARN", None, "m", "[]"),
            line("ERROR", None, "m", "[]")
        ]
    );
}

#[test]
fn tracing_logger_maps_each_level() {
    let sink = Sink::default();
    let lines = sink.0.clone();
    tracing::subscriber::with_default(sink, || {
        let logger = TracingLogger::new(Level::Debug);
        for level in [Level::Debug, Level::Info, Level::Warn, Level::Error] {
            logger.log(&Record {
                level,
                plugin: None,
                message: "m",
                fields: &[],
            });
        }
    });
    let levels: Vec<String> = lines
        .lock()
        .unwrap()
        .iter()
        .map(|l| l.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(levels, ["DEBUG", "INFO", "WARN", "ERROR"]);
}

// ---- A subscriber that turns each event into a `line` -----------------------------------------

#[derive(Default)]
struct Sink(Arc<Mutex<Vec<String>>>);

#[derive(Default)]
struct Fields {
    plugin: Option<String>,
    message: String,
    fields: String,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "plugin" => self.plugin = Some(value.to_owned()),
            name => panic!("unexpected str field {name}"),
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => self.message = format!("{value:?}"),
            "fields" => self.fields = format!("{value:?}"),
            name => panic!("unexpected field {name}"),
        }
    }
}

impl Subscriber for Sink {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &SpanRecord<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut f = Fields::default();
        event.record(&mut f);
        let level = event.metadata().level().as_str();
        self.0
            .lock()
            .unwrap()
            .push(line(level, f.plugin.as_deref(), &f.message, &f.fields));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}
