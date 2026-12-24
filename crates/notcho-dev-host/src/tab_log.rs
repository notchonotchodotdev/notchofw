//! Plugin logs for the simulator's console (spec §16): every record goes to the inner logger
//! (the terminal), and each one about a plugin also to the tab as `plugin.log`, bounded like the
//! sandbox's console (§13.2): 100 lines a second per plugin, each cut to 8 KB.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use notcho_core::clock::Clock;
use notcho_core::log::{Level, Logger, Record};
use notcho_core::sandbox::cut;
use notcho_devserver::link::Link;
use notcho_protocol::wire::PluginLog;

/// Lines per plugin per second that reach the tab; the rest are counted and summarised.
const LINES_PER_SECOND: usize = 100;
const SECOND: Duration = Duration::from_secs(1);

/// One plugin's current second.
struct Window {
    started: Duration,
    sent: usize,
    dropped: usize,
}

/// A logger that also sends plugin records to the tab once [`Self::attach`] gives it the link.
pub struct TabLogger {
    inner: Arc<dyn Logger>,
    clock: Arc<dyn Clock>,
    tab: OnceLock<Arc<Link>>,
    windows: Mutex<HashMap<String, Window>>,
}

impl TabLogger {
    pub fn new(inner: Arc<dyn Logger>, clock: Arc<dyn Clock>) -> Self {
        Self {
            inner,
            clock,
            tab: OnceLock::new(),
            windows: Mutex::default(),
        }
    }

    /// Sends plugin records to `link`'s tab from now on. The devserver starts after the sandbox
    /// engine gets its logger, hence this late binding; a second link is ignored.
    pub fn attach(&self, link: Arc<Link>) {
        _ = self.tab.set(link);
    }

    /// Sends what `plugin`'s current second dropped now, as it unloads, so the tab hears of it
    /// even if the plugin never logs again; its next run starts a fresh second.
    pub fn unloaded(&self, plugin: &str) {
        let window = self
            .windows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(plugin);
        if let (Some(link), Some(window)) = (self.tab.get(), window) {
            Self::summarise(link, plugin, window.dropped);
        }
    }

    fn summarise(link: &Link, plugin: &str, dropped: usize) {
        if dropped > 0 {
            let summary = format!(
                "dropped {dropped} log lines: at most {LINES_PER_SECOND} a second reach the simulator"
            );
            Self::send(link, plugin, Level::Warn, &summary);
        }
    }

    fn send(link: &Link, plugin: &str, level: Level, message: &str) {
        link.plugin_log(PluginLog {
            plugin: plugin.to_owned(),
            level,
            message: cut(message).into_owned(),
        });
    }
}

impl Logger for TabLogger {
    fn log(&self, record: &Record<'_>) {
        self.inner.log(record);
        let (Some(link), Some(plugin)) = (self.tab.get(), record.plugin) else {
            return;
        };
        let now = self.clock.monotonic();
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        let window = windows.entry(plugin.to_owned()).or_insert(Window {
            started: now,
            sent: 0,
            dropped: 0,
        });
        if now.saturating_sub(window.started) >= SECOND {
            Self::summarise(link, plugin, window.dropped);
            *window = Window {
                started: now,
                sent: 0,
                dropped: 0,
            };
        }
        if window.sent < LINES_PER_SECOND {
            window.sent += 1;
            Self::send(link, plugin, record.level, record.message);
        } else {
            window.dropped += 1;
        }
    }
}
