//! Plugin timers (spec §11.3, §13.2, ADR 0004): `setTimeout` and its kin, armed on the
//! `Scheduler` port, so their deadlines count time asleep.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use notcho_core::clock::Clock;
use notcho_core::scheduler::{ClockScheduler, Scheduler, TimerId};
use rquickjs::convert::Coerced;
use rquickjs::function::{Opt, Rest};
use rquickjs::{Ctx, Exception, FromJs, Function, Persistent, Value};

/// At most this many timers can be live (armed and not cleared) per plugin (spec §13.2).
const MAX_LIVE: usize = 100;

/// A shorter interval would keep the plugin's thread busy; 16 ms is one frame at 60 fps.
const MIN_INTERVAL: Duration = Duration::from_millis(16);

/// A timeout nested deeper than this in timer callbacks waits at least [`NESTED_MIN_DELAY`], as in
/// browsers, so a chain of 0 ms timeouts can't keep the plugin's thread busy.
const MAX_UNCLAMPED_NESTING: u32 = 5;

const NESTED_MIN_DELAY: Duration = Duration::from_millis(4);

/// The longest delay, in ms: browsers keep delays in 32 bits too.
const MAX_DELAY_MS: f64 = 2_147_483_647.0;

/// A timer's callback and the extra arguments it gets.
#[derive(Clone)]
pub struct Callback {
    function: Persistent<Function<'static>>,
    args: Vec<Persistent<Value<'static>>>,
}

impl Callback {
    /// Calls the callback in `ctx`, the context that armed it.
    pub fn call(&self, ctx: &Ctx<'_>) -> rquickjs::Result<()> {
        let saved_here = "saved in this runtime";
        let function = self.function.clone().restore(ctx).expect(saved_here);
        let args: Vec<_> = self
            .args
            .iter()
            .map(|arg| arg.clone().restore(ctx).expect(saved_here))
            .collect();
        function.call((Rest(args),))
    }
}

struct Timer {
    /// What the plugin sees.
    id: f64,
    scheduled: TimerId,
    repeats: bool,
    /// How many timer callbacks deep it was set, counting its own.
    nesting: u32,
    callback: Callback,
}

/// One plugin's live timers.
pub struct Timers {
    scheduler: ClockScheduler,
    live: RefCell<Vec<Timer>>,
    last_id: Cell<f64>,
    /// The nesting of the timer whose callback is running; 0 outside one.
    running: Cell<u32>,
}

impl Timers {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            scheduler: ClockScheduler::new(clock),
            live: RefCell::default(),
            last_id: Cell::new(0.0),
            running: Cell::new(0),
        }
    }

    /// Defines `setTimeout`, `setInterval`, `clearTimeout` and `clearInterval` in `ctx`.
    pub fn install<'js>(self: &Rc<Self>, ctx: &Ctx<'js>) -> rquickjs::Result<()> {
        let globals = ctx.globals();
        for (name, repeats) in [("setTimeout", false), ("setInterval", true)] {
            let timers = Rc::clone(self);
            let set = move |ctx: Ctx<'js>,
                            callback: Value<'js>,
                            delay: Opt<Value<'js>>,
                            args: Rest<Value<'js>>| {
                timers.set(&ctx, name, callback, delay, args, repeats)
            };
            globals.set(name, Function::new(ctx.clone(), set)?.with_name(name)?)?;
        }
        for name in ["clearTimeout", "clearInterval"] {
            let timers = Rc::clone(self);
            let clear = move |id: Opt<Value<'js>>| timers.cancel(id);
            globals.set(name, Function::new(ctx.clone(), clear)?.with_name(name)?)?;
        }
        Ok(())
    }

    /// The earliest deadline, in the clock's monotonic time.
    pub fn next_deadline(&self) -> Option<Duration> {
        self.scheduler.next_deadline()
    }

    /// Hands each due timer's callback to `run`, in deadline order. A timeout is no longer live by
    /// then, so its callback can arm another in its place.
    pub fn fire_due(&self, run: &mut dyn FnMut(&Callback)) {
        self.scheduler.fire_due(&mut |scheduled| {
            let (callback, nesting) = {
                let mut live = self.live.borrow_mut();
                let index = live
                    .iter()
                    .position(|t| t.scheduled == scheduled)
                    .expect("a timer is live while it is armed");
                let nesting = live[index].nesting;
                if live[index].repeats {
                    (live[index].callback.clone(), nesting)
                } else {
                    (live.swap_remove(index).callback, nesting)
                }
            }; // Not borrowed while the callback runs: it may set or clear timers.
            self.running.set(nesting);
            run(&callback);
            self.running.set(0);
        });
    }

    /// Drops every timer, and the JS values they hold. Must run before the runtime is freed.
    pub fn clear(&self) {
        self.scheduler.clear();
        self.live.borrow_mut().clear();
    }

    fn set<'js>(
        &self,
        ctx: &Ctx<'js>,
        name: &str,
        callback: Value<'js>,
        delay: Opt<Value<'js>>,
        args: Rest<Value<'js>>,
        repeats: bool,
    ) -> rquickjs::Result<f64> {
        let Some(function) = callback.into_function() else {
            // A string would need a compiler, which the sandbox doesn't have (ADR 0005).
            return Err(Exception::throw_type(
                ctx,
                &format!("{name} needs a function"),
            ));
        };
        let delay = delay_of(ctx, delay)?; // May run plugin code, so the limit is checked after.
        if self.live.borrow().len() >= MAX_LIVE {
            return Err(Exception::throw_range(
                ctx,
                "at most 100 timers can be live at once",
            ));
        }
        let nesting = self.running.get().saturating_add(1);
        let delay = if nesting > MAX_UNCLAMPED_NESTING {
            delay.max(NESTED_MIN_DELAY)
        } else {
            delay
        };
        let scheduled = if repeats {
            self.scheduler.set_interval(delay.max(MIN_INTERVAL))
        } else {
            self.scheduler.set_timeout(delay)
        };
        let id = self.last_id.get() + 1.0;
        self.last_id.set(id);
        self.live.borrow_mut().push(Timer {
            id,
            scheduled,
            repeats,
            nesting,
            callback: Callback {
                function: Persistent::save(ctx, function),
                args: args
                    .0
                    .into_iter()
                    .map(|arg| Persistent::save(ctx, arg))
                    .collect(),
            },
        });
        Ok(id)
    }

    /// Cancels the timer `id` names. Anything else, including a timer that's gone, is ignored.
    fn cancel(&self, id: Opt<Value<'_>>) {
        let Some(id) = id.0.and_then(|value| value.as_number()) else {
            return;
        };
        let mut live = self.live.borrow_mut();
        if let Some(index) = live.iter().position(|t| t.id == id) {
            self.scheduler.cancel(live.swap_remove(index).scheduled);
        }
    }
}

/// A delay as `setTimeout` reads it: a number of ms, where anything not a positive finite number
/// means 0. Fractions of a ms are dropped.
fn delay_of<'js>(ctx: &Ctx<'js>, delay: Opt<Value<'js>>) -> rquickjs::Result<Duration> {
    let Some(delay) = delay.0 else {
        return Ok(Duration::ZERO);
    };
    let ms = Coerced::<f64>::from_js(ctx, delay)?.0;
    if !ms.is_finite() || ms <= 0.0 {
        return Ok(Duration::ZERO);
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number between 0 and MAX_DELAY_MS"
    )]
    Ok(Duration::from_millis(ms.min(MAX_DELAY_MS).trunc() as u64))
}
