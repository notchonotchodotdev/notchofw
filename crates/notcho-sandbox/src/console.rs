//! `console` (spec §11.3, §13.2, T-608): `web.js` formats each line; this sends it to the `Logger`
//! port with the plugin's id, cutting long lines and dropping lines over the rate limit.

use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use notcho_core::clock::Clock;
use notcho_core::log::{Level, Logger, Record};
use rquickjs::{Ctx, Function, Object};

use crate::quickjs::BUNDLE;
use crate::sourcemap::SourceMap;

/// Lines kept per plugin per second; the rest are counted and summarised.
const LINES_PER_SECOND: usize = 100;

/// The longest line kept, in bytes of UTF-8.
const MAX_LINE: usize = 8 * 1024;

const SECOND: Duration = Duration::from_secs(1);

/// The rate limit's current second.
#[derive(Clone, Copy)]
struct Window {
    started: Duration,
    kept: usize,
    dropped: usize,
}

/// One plugin's console.
pub struct Console {
    plugin: String,
    logger: Arc<dyn Logger>,
    clock: Arc<dyn Clock>,
    window: Cell<Window>,
}

impl Console {
    pub fn new(plugin: String, logger: Arc<dyn Logger>, clock: Arc<dyn Clock>) -> Self {
        let window = Window {
            started: clock.monotonic(),
            kept: 0,
            dropped: 0,
        };
        Self {
            plugin,
            logger,
            clock,
            window: Cell::new(window),
        }
    }

    /// Adds `debug`, `info`, `warn` and `error` to `natives`: each logs the line it gets, with the
    /// stack frames in it showing the plugin's own sources when it has a source map (T-610).
    pub fn install<'js>(
        self: &Rc<Self>,
        ctx: &Ctx<'js>,
        natives: &Object<'js>,
    ) -> rquickjs::Result<()> {
        for (name, level) in [
            ("debug", Level::Debug),
            ("info", Level::Info),
            ("warn", Level::Warn),
            ("error", Level::Error),
        ] {
            let console = Rc::clone(self);
            let log = move |ctx: Ctx<'js>, line: String| match ctx.userdata::<SourceMap>() {
                Some(map) => console.log(level, &map.apply(&line, BUNDLE)),
                None => console.log(level, &line),
            };
            natives.set(name, Function::new(ctx.clone(), log)?)?;
        }
        Ok(())
    }

    /// Logs `line`, unless the plugin has already logged its share this second.
    pub fn log(&self, level: Level, line: &str) {
        let now = self.clock.monotonic();
        let mut window = self.window.get();
        if now.saturating_sub(window.started) >= SECOND {
            self.summarise(window.dropped);
            window = Window {
                started: now,
                kept: 0,
                dropped: 0,
            };
        }
        if window.kept < LINES_PER_SECOND {
            window.kept += 1;
            self.write(level, &cut(line));
        } else {
            window.dropped += 1;
        }
        self.window.set(window);
    }

    /// Logs how many lines this second dropped so far, if any. For when the sandbox stops.
    pub fn flush(&self) {
        let mut window = self.window.get();
        self.summarise(window.dropped);
        window.dropped = 0;
        self.window.set(window);
    }

    fn summarise(&self, dropped: usize) {
        if dropped > 0 {
            let summary = format!(
                "dropped {dropped} console lines: at most {LINES_PER_SECOND} a second are kept"
            );
            self.write(Level::Warn, &summary);
        }
    }

    fn write(&self, level: Level, message: &str) {
        self.logger.log(&Record {
            level,
            plugin: Some(&self.plugin),
            message,
            fields: &[],
        });
    }
}

/// `line`, cut to [`MAX_LINE`] bytes at a character boundary, saying how much was cut.
fn cut(line: &str) -> Cow<'_, str> {
    if line.len() <= MAX_LINE {
        return Cow::Borrowed(line);
    }
    let end = line.floor_char_boundary(MAX_LINE);
    Cow::Owned(format!(
        "{}… ({} more bytes)",
        &line[..end],
        line.len() - end
    ))
}
