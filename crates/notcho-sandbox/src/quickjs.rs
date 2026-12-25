//! The QuickJS adapter (ADR 0005): one thread and one `rquickjs` runtime per plugin.

use std::cell::{Cell, RefCell};
use std::panic::{self, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use notcho_core::clock::{Clock, SystemClock};
use notcho_core::log::{Level, Logger, TracingLogger};
use notcho_protocol::bridge::HostError;
use notcho_protocol::event::RequestId;
use rquickjs::context::intrinsic;
use rquickjs::convert::Coerced;
use rquickjs::function::{Rest, This};
use rquickjs::promise::PromiseState;
use rquickjs::{Context, Ctx, Filter, FromJs, Module, Object, Persistent, Promise, Runtime, Value};
use serde_json::Value as Json;

use crate::bridge::{self, Bridge};
use crate::console::Console;
use crate::cpu::{CpuClock, ThreadCpuClock};
use crate::rejections::Rejections;
use crate::sourcemap::SourceMap;
use crate::timers::{Callback, Timers};
use crate::web;
use notcho_core::sandbox::{
    Answered, Done, JobError, Load, NextDeadline, Outbound, Outbox, Sandbox, ScriptEngine, cut,
};

/// Every intrinsic except `Eval` (no compiler, so no `eval` or `new Function`), `Performance` and
/// `DOMException`, which spec §11.6 leaves out.
type SandboxIntrinsics = (
    intrinsic::Date,
    intrinsic::RegExpCompiler,
    intrinsic::RegExp,
    intrinsic::Json,
    intrinsic::Proxy,
    intrinsic::MapSet,
    intrinsic::TypedArrays,
    intrinsic::Promise,
    intrinsic::WeakRef,
);

/// The globals spec §11.6 allows: the ES2023 built-ins, then the web APIs the sandbox provides.
/// Every other global is deleted when the context is created (ADR 0005).
const ALLOWED_GLOBALS: &[&str] = &[
    // ES2023
    "AggregateError",
    "Array",
    "ArrayBuffer",
    "Atomics",
    "BigInt",
    "BigInt64Array",
    "BigUint64Array",
    "Boolean",
    "DataView",
    "Date",
    "Error",
    "EvalError",
    "FinalizationRegistry",
    "Float32Array",
    "Float64Array",
    "Function",
    "Infinity",
    "Int16Array",
    "Int32Array",
    "Int8Array",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Object",
    "Promise",
    "Proxy",
    "RangeError",
    "ReferenceError",
    "Reflect",
    "RegExp",
    "Set",
    "SharedArrayBuffer",
    "String",
    "Symbol",
    "SyntaxError",
    "TypeError",
    "URIError",
    "Uint16Array",
    "Uint32Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "WeakMap",
    "WeakRef",
    "WeakSet",
    "decodeURI",
    "decodeURIComponent",
    "encodeURI",
    "encodeURIComponent",
    "escape",
    "globalThis",
    "isFinite",
    "isNaN",
    "parseFloat",
    "parseInt",
    "undefined",
    "unescape",
    // Web APIs
    "AbortController",
    "AbortSignal",
    "Headers",
    "Request",
    "Response",
    "TextDecoder",
    "TextEncoder",
    "URL",
    "URLSearchParams",
    "atob",
    "btoa",
    "clearInterval",
    "clearTimeout",
    "console",
    "crypto",
    "fetch",
    "performance",
    "queueMicrotask",
    "setInterval",
    "setTimeout",
    "structuredClone",
];

/// Heap limit per plugin (spec §13.2).
const HEAP_LIMIT: usize = 64 * 1024 * 1024;

/// JS stack limit per plugin (spec §13.2). QuickJS frames are about 4.5 times larger when built with
/// MSVC, so Windows gets 5 times the bytes and the same depth, about 500 levels (ADR 0005).
const STACK_LIMIT: usize = if cfg!(windows) { 5 } else { 1 } * 512 * 1024;

/// CPU time per job, microtasks included (spec §13.2).
const CPU_BUDGET: Duration = Duration::from_millis(50);

/// CPU time a plugin may bank (spec §13.2): it earns half a second each second, up to this.
const CPU_BANK: Duration = Duration::from_secs(1);

/// How QuickJS reports a failed allocation when it can still allocate the error.
const OUT_OF_MEMORY: &str = "InternalError: out of memory";

/// The JS stack plus 1.5 MB of headroom for native and Rust frames (ADR 0005).
const THREAD_STACK: usize = STACK_LIMIT + 1536 * 1024;

/// The bundle's module name, as it shows in stack traces.
pub(crate) const BUNDLE: &str = "plugin.js";

/// Runs each plugin in its own `rquickjs` runtime on its own thread.
pub struct QuickJsEngine {
    cpu: Arc<dyn CpuClock>,
    clock: Arc<dyn Clock>,
    logger: Arc<dyn Logger>,
}

impl QuickJsEngine {
    /// The engine, measuring CPU time with the OS's per-thread clock and timers on the system's, and
    /// logging with `tracing`.
    #[must_use]
    pub fn new() -> Self {
        Self::with_cpu_clock(Arc::new(ThreadCpuClock))
    }

    /// The engine, measuring CPU time with `cpu`.
    #[must_use]
    pub fn with_cpu_clock(cpu: Arc<dyn CpuClock>) -> Self {
        Self::with_clocks(cpu, Arc::new(SystemClock))
    }

    /// The engine, measuring CPU time with `cpu` and timer deadlines with `clock`.
    #[must_use]
    pub fn with_clocks(cpu: Arc<dyn CpuClock>, clock: Arc<dyn Clock>) -> Self {
        Self {
            cpu,
            clock,
            logger: Arc::new(TracingLogger::new(Level::Debug)),
        }
    }

    /// The engine, sending what plugins log with `console` to `logger` instead of `tracing`.
    #[must_use]
    pub fn with_logger(self, logger: Arc<dyn Logger>) -> Self {
        Self { logger, ..self }
    }
}

impl Default for QuickJsEngine {
    fn default() -> Self {
        Self::new()
    }
}

enum Message {
    Call(String, Vec<Json>, Answer),
    Reply(RequestId, Result<Json, HostError>),
    /// Fire the timers that are due.
    Wake,
    /// Fire the timers that are due, then answer the next deadline.
    NextDeadline(NextDeadline),
}

impl ScriptEngine for QuickJsEngine {
    fn start(&self, load: Load, loaded: Done, outbox: Outbox) -> Box<dyn Sandbox> {
        let (messages, inbox) = mpsc::channel();
        let cpu = Arc::clone(&self.cpu);
        let clock = Arc::clone(&self.clock);
        let logger = Arc::clone(&self.logger);
        thread::Builder::new()
            .name("notcho-plugin".to_owned())
            .stack_size(THREAD_STACK)
            .spawn(move || {
                let plugin = panic::catch_unwind(AssertUnwindSafe(|| {
                    Plugin::load(load, cpu, Arc::clone(&clock), logger, outbox)
                }));
                serve(
                    plugin.unwrap_or(Err(JobError::Panicked)),
                    &*clock,
                    loaded,
                    &inbox,
                );
            })
            .expect("the OS starts a plugin thread");
        Box::new(QuickJsSandbox(messages))
    }
}

struct QuickJsSandbox(mpsc::Sender<Message>);

// A message the thread refuses or drops is a call answered as crashed, or nothing to answer.
impl Sandbox for QuickJsSandbox {
    fn call(&self, method: String, args: Vec<Json>, answered: Answered) {
        _ = self
            .0
            .send(Message::Call(method, args, Answer(Some(answered))));
    }

    fn reply(&self, id: RequestId, outcome: Result<Json, HostError>) {
        _ = self.0.send(Message::Reply(id, outcome));
    }

    fn wake(&self) {
        _ = self.0.send(Message::Wake);
    }

    fn next_deadline(&self, answered: NextDeadline) {
        _ = self.0.send(Message::NextDeadline(answered));
    }
}

/// A call's [`Answered`], which answers [`JobError::Crashed`] if it's dropped unanswered: the
/// sandbox stopped, or its thread panicked, first.
struct Answer(Option<Answered>);

impl Answer {
    fn send(mut self, outcome: Result<Json, JobError>) {
        let answered = self.0.take().expect("only dropping takes it otherwise");
        answered(outcome);
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Some(answered) = self.0.take() {
            answered(Err(JobError::Crashed));
        }
    }
}

/// The plugin thread's event loop: reports the load, then takes turns until the handle drops.
/// Timers still armed and calls still waiting then are dropped with the plugin. A panic stops the
/// plugin, as a crash, and the thread serves on, answering calls as crashed (spec §3 rule 5).
fn serve(
    plugin: Result<Plugin, JobError>,
    clock: &dyn Clock,
    loaded: Done,
    inbox: &mpsc::Receiver<Message>,
) {
    let (mut plugin, outcome) = match plugin {
        Ok(plugin) => (Some(plugin), Ok(())),
        Err(error) => (None, Err(error)),
    };
    loaded(outcome);
    loop {
        match panic::catch_unwind(AssertUnwindSafe(|| turn(&mut plugin, clock, inbox))) {
            Ok(true) => {}
            Ok(false) => return,
            Err(_) => {
                if let Some(live) = plugin.take() {
                    live.bridge.send(Outbound::Failed(JobError::Panicked));
                }
            }
        }
    }
}

/// One turn of the event loop: fires due timers, answers calls whose promises settled, reports
/// unhandled rejections, then handles the next message. Returns `false` once the handle dropped.
fn turn(plugin: &mut Option<Plugin>, clock: &dyn Clock, inbox: &mpsc::Receiver<Message>) -> bool {
    if plugin.as_ref().is_some_and(Plugin::catch_up) {
        *plugin = None; // Frees the heap now, not when the handle drops.
    }
    let wait = plugin
        .as_ref()
        .and_then(|live| live.timers.next_deadline())
        .map(|deadline| deadline.saturating_sub(clock.monotonic()));
    let Some(message) = receive(inbox, wait) else {
        return false;
    };
    let stopped = match (message, &*plugin) {
        (Message::Call(method, args, answer), Some(live)) => live.call(&method, args, answer),
        (Message::Reply(id, outcome), Some(live)) => live.reply(id, outcome),
        // The clock may have moved since this turn began, so what fell due meanwhile runs first.
        (Message::NextDeadline(answered), Some(live)) => {
            let stopped = live.catch_up();
            answered(live.timers.next_deadline().filter(|_| !stopped));
            stopped
        }
        (Message::NextDeadline(answered), None) => {
            answered(None);
            false
        }
        _ => false, // A wake, or a message after the plugin stopped: dropping a call answers it.
    };
    if stopped {
        *plugin = None;
    }
    true
}

/// The next message, or a wake once `wait` has passed; `None` once the handle has dropped.
fn receive(inbox: &mpsc::Receiver<Message>, wait: Option<Duration>) -> Option<Message> {
    let Some(wait) = wait else {
        return inbox.recv().ok();
    };
    match inbox.recv_timeout(wait) {
        Err(RecvTimeoutError::Disconnected) => None,
        received => Some(received.unwrap_or(Message::Wake)),
    }
}

/// A call whose method returned a promise that hasn't settled yet.
type Awaiting = (Persistent<Promise<'static>>, Answer);

/// A loaded plugin: its sandbox context, its definition, its timers, its bridge, the calls waiting
/// on promises and its CPU budget.
struct Plugin {
    // Declared first so it's released while its runtime still exists.
    definition: Persistent<Object<'static>>,
    awaiting: RefCell<Vec<Awaiting>>,
    rejections: Rc<Rejections>,
    timers: Rc<Timers>,
    bridge: Rc<Bridge>,
    console: Rc<Console>,
    context: Context,
    budget: Rc<Budget>,
}

impl Drop for Plugin {
    fn drop(&mut self) {
        self.console.flush();
        // These hold JS values; the runtime must still exist when they're released.
        self.timers.clear();
        self.bridge.clear();
        self.awaiting.get_mut().clear(); // Answers them as crashed.
    }
}

impl Plugin {
    fn load(
        load: Load,
        cpu: Arc<dyn CpuClock>,
        clock: Arc<dyn Clock>,
        logger: Arc<dyn Logger>,
        outbox: Outbox,
    ) -> Result<Self, JobError> {
        let runtime = Runtime::new().map_err(|_| JobError::OutOfMemory)?;
        runtime.set_memory_limit(HEAP_LIMIT);
        runtime.set_max_stack_size(STACK_LIMIT);
        let budget = Rc::new(Budget {
            cpu,
            clock: Arc::clone(&clock),
            started: Cell::new(None),
            spent: Cell::new(false),
            debt: Cell::new(Duration::ZERO),
            settled: Cell::new(clock.monotonic()),
        });
        runtime.set_interrupt_handler(Some(Box::new({
            let budget = Rc::clone(&budget);
            move || budget.check()
        })));
        // Declared after the runtime, so its JS values are released first on every way out.
        let rejections = Rejections::track(&runtime);
        let context =
            Context::custom::<SandboxIntrinsics>(&runtime).map_err(|_| JobError::OutOfMemory)?;
        if let Some(map) = load.source_map.as_deref().and_then(SourceMap::parse) {
            // Nothing borrows the runtime's userdata yet, so storing it can't fail.
            context.with(|ctx| _ = ctx.store_userdata(map));
        }
        let web = compile(&runtime, web::NAME, web::SOURCE)?;
        let bytecode = compile(&runtime, BUNDLE, &load.bundle)?;
        let console = Rc::new(Console::new(load.plugin, logger, Arc::clone(&clock)));
        let timers = Rc::new(Timers::new(Arc::clone(&clock)));
        let bridge = Rc::new(Bridge::new(load.declared, outbox));
        let definition = context
            .with(|ctx| {
                // The sandbox's own setup runs outside any job, so it can't be interrupted.
                set_up(&ctx, &timers, &console, &bridge, &web, clock).map_err(|_| threw(&ctx))?;
                budget.run(|| {
                    // SAFETY: `compile` just wrote these bytes in this runtime; bytecode from a package or
                    // from disk is never loaded (ADR 0005).
                    let module =
                        unsafe { Module::load(ctx.clone(), &bytecode) }.map_err(|_| threw(&ctx))?;
                    let (module, evaluated) = module.eval().map_err(|_| threw(&ctx))?;
                    drain(&ctx)?;
                    match evaluated.state() {
                        PromiseState::Pending => return Err(JobError::Unsettled),
                        PromiseState::Rejected => {
                            _ = evaluated.result::<Value>(); // Throws the rejection reason.
                            return Err(threw(&ctx));
                        }
                        PromiseState::Resolved => {}
                    }
                    let exports = module.namespace().map_err(|_| threw(&ctx))?;
                    if !exports.contains_key("default").map_err(|_| threw(&ctx))? {
                        return Err(JobError::NoDefaultExport);
                    }
                    let definition: Value = exports.get("default").map_err(|_| threw(&ctx))?;
                    match definition.into_object() {
                        Some(object) if !object.is_function() && !object.is_array() => {
                            Ok(Persistent::save(&ctx, object))
                        }
                        _ => Err(JobError::NotAPluginDefinition),
                    }
                })
            })
            // A failed load can leave host calls waiting and timers armed; their JS values go while
            // the runtime lives.
            .inspect_err(|_| {
                bridge.clear();
                timers.clear();
            })?;
        Ok(Self {
            definition,
            awaiting: RefCell::default(),
            rejections,
            timers,
            bridge,
            console,
            context,
            budget,
        })
    }

    /// Fires the due timers, answers the calls whose promises have settled, then reports the
    /// promises rejected with no handler. Returns whether that stopped the sandbox.
    fn catch_up(&self) -> bool {
        let stopped = self.fire_due() || self.settle();
        if !stopped {
            self.report_unhandled();
        }
        stopped
    }

    /// Reports each promise rejected with no handler since the last report as a failed job.
    /// Showing a reason can run plugin code, so that's a job of its own; without any, no job runs.
    fn report_unhandled(&self) {
        let reasons = self.rejections.take();
        if reasons.is_empty() {
            return;
        }
        let shown = self.budget.run(|| {
            self.context.with(|ctx| {
                Ok(reasons
                    .into_iter()
                    .map(|reason| describe(&reason.restore(&ctx).expect("saved in this runtime")))
                    .collect::<Vec<_>>())
            })
        });
        match shown {
            Ok(reasons) => {
                for reason in reasons {
                    self.bridge.send(Outbound::Failed(JobError::Threw(reason)));
                }
            }
            Err(error) => self.bridge.send(Outbound::Failed(error)),
        }
    }

    /// Runs each due timer as a job of its own and reports the ones that fail. Returns whether one
    /// stopped the sandbox; the timers due after it don't run.
    fn fire_due(&self) -> bool {
        let mut stopped = false;
        self.timers.fire_due(&mut |callback| {
            if stopped {
                return;
            }
            if let Err(error) = self.run(callback) {
                stopped = error.stops_sandbox();
                self.bridge.send(Outbound::Failed(error));
            }
        });
        stopped
    }

    fn run(&self, callback: &Callback) -> Result<(), JobError> {
        self.budget.run(|| {
            self.context.with(|ctx| {
                callback.call(&ctx).map_err(|_| threw(&ctx))?;
                drain(&ctx)
            })
        })
    }

    /// Calls `method` with `args`. `answered` gets the outcome now, or once the promise it
    /// returned settles. Returns whether the call stopped the sandbox.
    fn call(&self, method: &str, args: Vec<Json>, answer: Answer) -> bool {
        let outcome = self.budget.run(|| {
            self.context.with(|ctx| {
                let definition = self
                    .definition
                    .clone()
                    .restore(&ctx)
                    .expect("saved in this runtime");
                let value: Value = definition.get(method).map_err(|_| threw(&ctx))?;
                if value.is_undefined() {
                    return Ok(Ok(Json::Null));
                }
                let Some(function) = value.as_function() else {
                    return Err(JobError::Threw(format!(
                        "TypeError: {method} is not a function"
                    )));
                };
                let mut args = args
                    .iter()
                    .map(|arg| ctx.json_parse(arg.to_string()))
                    .collect::<rquickjs::Result<Vec<_>>>()
                    .map_err(|_| threw(&ctx))?;
                if method == "onLoad" {
                    let info = if args.is_empty() {
                        Value::new_undefined(ctx.clone())
                    } else {
                        args.remove(0)
                    };
                    args.insert(0, self.bridge.host(&ctx, info).map_err(|_| threw(&ctx))?);
                }
                let result: Value = function
                    .call((This(definition), Rest(args)))
                    .map_err(|_| threw(&ctx))?;
                drain(&ctx)?;
                // A promise is answered by `settle`, which runs before the next message.
                match result.clone().into_promise() {
                    Some(promise) => Ok(Err(Persistent::save(&ctx, promise))),
                    None => bridge::returned(&ctx, result)
                        .map_err(|_| threw(&ctx))
                        .map(Ok),
                }
            })
        });
        match outcome {
            Ok(Ok(value)) => answer.send(Ok(value)),
            Ok(Err(promise)) => self.awaiting.borrow_mut().push((promise, answer)),
            Err(error) => {
                let stopped = error.stops_sandbox();
                answer.send(Err(error));
                return stopped;
            }
        }
        false
    }

    /// Answers each call whose promise has settled, reading its value under a budget of its own.
    /// Returns whether that stopped the sandbox.
    fn settle(&self) -> bool {
        let mut awaiting = self.awaiting.take().into_iter();
        while let Some((promise, answer)) = awaiting.next() {
            let outcome = self.budget.run(|| {
                self.context.with(|ctx| {
                    let promise = promise
                        .clone()
                        .restore(&ctx)
                        .expect("saved in this runtime");
                    if promise.state() == PromiseState::Pending {
                        return Ok(None);
                    }
                    self.rejections.forget(&ctx, promise.as_value()); // The core handles it.
                    match promise.result::<Value>() {
                        Some(Ok(value)) => bridge::returned(&ctx, value)
                            .map_err(|_| threw(&ctx))
                            .map(Some),
                        _ => Err(threw(&ctx)), // Rejected: `result` threw the reason.
                    }
                })
            });
            match outcome {
                Ok(None) => self.awaiting.borrow_mut().push((promise, answer)),
                Ok(Some(value)) => answer.send(Ok(value)),
                Err(error) => {
                    let stopped = error.stops_sandbox();
                    answer.send(Err(error));
                    if stopped {
                        // The rest are answered as crashed when the plugin drops.
                        self.awaiting.borrow_mut().extend(awaiting);
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Answers host call `id`, as a job of its own. Returns whether that stopped the sandbox.
    fn reply(&self, id: RequestId, outcome: Result<Json, HostError>) -> bool {
        let outcome = self.budget.run(|| {
            self.context.with(|ctx| {
                self.bridge
                    .reply(&ctx, id, outcome)
                    .map_err(|_| threw(&ctx))?;
                drain(&ctx)
            })
        });
        let Err(error) = outcome else {
            return false;
        };
        let stopped = error.stops_sandbox();
        self.bridge.send(Outbound::Failed(error));
        stopped
    }
}

/// One job's CPU budget, checked by the runtime's interrupt handler. QuickJS polls the handler
/// between bytecode instructions and in callbacks, so the job and the microtasks it drains are
/// covered, and its "interrupted" error can't be caught (ADR 0005). Outside a job (the sandbox's
/// own setup) nothing is interrupted.
///
/// QuickJS polls only every 10,000 instructions, so a job of costly builtins can run far past its
/// budget before a poll, or end first. So each job is also charged the CPU it used when it ends,
/// against the plugin's bank: [`CPU_BANK`], earned back at half a second a second. While the
/// plugin owes more than the bank, its jobs are refused without running ([`JobError::Refused`],
/// which the core counts as an interrupt).
///
/// shortcut: a job still runs up to 10,000 of its costliest builtin calls before a poll stops it.
/// rquickjs has no setting for that: QuickJS-NG hard-codes `JS_INTERRUPT_COUNTER_INIT` (no
/// `#ifndef`) in a private struct, so lowering it needs a patched rquickjs-sys, if that proves too long.
struct Budget {
    cpu: Arc<dyn CpuClock>,
    clock: Arc<dyn Clock>,
    /// When the running job started, in thread CPU time; `None` between jobs.
    started: Cell<Option<Duration>>,
    spent: Cell<bool>,
    /// CPU time used and not yet earned back.
    debt: Cell<Duration>,
    /// When `debt` was last paid down, in the clock's monotonic time.
    settled: Cell<Duration>,
}

impl Budget {
    /// Runs `job` under a fresh budget, or refuses it while the plugin owes more than its bank.
    fn run<T>(&self, job: impl FnOnce() -> Result<T, JobError>) -> Result<T, JobError> {
        let now = self.clock.monotonic();
        let earned = now.saturating_sub(self.settled.replace(now)) / 2;
        self.debt.set(self.debt.get().saturating_sub(earned));
        if self.debt.get() > CPU_BANK {
            return Err(JobError::Refused);
        }
        self.spent.set(false);
        let started = self.cpu.thread_time();
        self.started.set(Some(started));
        let outcome = job();
        self.started.set(None);
        let used = self.cpu.thread_time().saturating_sub(started);
        self.debt.set(self.debt.get() + used);
        match outcome {
            // A crash outranks the interrupt: the sandbox has stopped either way.
            Err(error) if error.stops_sandbox() => Err(error),
            _ if self.spent.get() || used > CPU_BUDGET => Err(JobError::Interrupted),
            outcome => outcome,
        }
    }

    /// The interrupt handler: whether the running job has used up its budget.
    fn check(&self) -> bool {
        let Some(started) = self.started.get() else {
            return false;
        };
        let spent = self.cpu.thread_time().saturating_sub(started) > CPU_BUDGET;
        if spent {
            self.spent.set(true);
        }
        spent
    }
}

/// Deletes every global [`ALLOWED_GLOBALS`] doesn't name.
fn restrict_globals(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    let names: Vec<String> = globals
        .own_keys(Filter::new().string())
        .collect::<rquickjs::Result<_>>()?;
    for name in names {
        if !ALLOWED_GLOBALS.contains(&name.as_str()) {
            globals.remove(name)?;
        }
    }
    Ok(())
}

/// Compiles `bundle` to module bytecode in a throwaway context that has a compiler. Plugin code
/// never runs there (ADR 0005).
fn compile(runtime: &Runtime, name: &str, source: &str) -> Result<Vec<u8>, JobError> {
    let compiler = Context::full(runtime).map_err(|_| JobError::OutOfMemory)?;
    compiler.with(|ctx| {
        Module::declare(ctx.clone(), name, source)
            .and_then(|module| module.write(rquickjs::WriteOptions::default()))
            .map_err(|_| threw(&ctx))
    })
}

/// Gives a new context exactly the §11.6 globals: deletes the rest, then adds the timers and the web
/// globals (`web.js`, compiled to `web`) with the console, `fetch` over the bridge and `Date` on
/// `clock`'s wall time.
fn set_up(
    ctx: &Ctx<'_>,
    timers: &Rc<Timers>,
    console: &Rc<Console>,
    bridge: &Rc<Bridge>,
    web: &[u8],
    clock: Arc<dyn Clock>,
) -> rquickjs::Result<()> {
    restrict_globals(ctx)?;
    timers.install(ctx)?;
    install_web(ctx, console, bridge, web, clock)
}

/// Runs `web.js`, compiled to `bytecode`, which defines the web globals and `console`.
fn install_web(
    ctx: &Ctx<'_>,
    console: &Rc<Console>,
    bridge: &Rc<Bridge>,
    bytecode: &[u8],
    clock: Arc<dyn Clock>,
) -> rquickjs::Result<()> {
    // SAFETY: `compile` just wrote these bytes in this runtime, from source built into the binary.
    let (module, _) = unsafe { Module::load(ctx.clone(), bytecode) }?.eval()?;
    let install: rquickjs::Function = module.namespace()?.get("default")?;
    let natives = web::natives(ctx, clock)?;
    console.install(ctx, &natives)?;
    bridge.add_natives(ctx, &natives)?;
    install.call((natives,))
}

/// Runs the microtasks queued so far.
fn drain(ctx: &Ctx<'_>) -> Result<(), JobError> {
    ctx.drain_jobs().map_err(|failed| {
        let exception = failed
            .into_value(ctx)
            .expect("only this context runs jobs, so its error is still kept");
        failure(&exception)
    })
}

/// Takes the pending exception as a [`JobError`].
fn threw(ctx: &Ctx<'_>) -> JobError {
    failure(&ctx.catch())
}

/// What an uncaught `exception` means.
fn failure(exception: &Value<'_>) -> JobError {
    // QuickJS throws null when it can't even allocate the error (ADR 0005).
    if exception.is_null() {
        return JobError::OutOfMemory;
    }
    match text_of(exception) {
        text if text == OUT_OF_MEMORY => JobError::OutOfMemory,
        text => JobError::Threw(with_stack(text, exception)),
    }
}

/// A thrown value as `String(value)` shows it, then its stack, if it has one.
fn describe(value: &Value<'_>) -> String {
    with_stack(text_of(value), value)
}

/// The value as `String(value)` would show it.
fn text_of(value: &Value<'_>) -> String {
    Coerced::<String>::from_js(value.ctx(), value.clone()).map_or_else(
        |_| {
            value.ctx().catch(); // toString threw; drop that too.
            "an exception that can't be shown as text".to_owned()
        },
        |text| text.0,
    )
}

/// `text`, then the stack of `value` on the lines after it, cut to 8 KB as console lines are, so
/// a plugin throwing megabytes sends the core no more (spec §13.2).
fn with_stack(text: String, value: &Value<'_>) -> String {
    cut(&stacked(text, value)).into_owned()
}

/// `text`, then the stack of `value` on the lines after it, if it has one as text. The stack shows
/// the plugin's own sources when it has a source map (T-610).
fn stacked(text: String, value: &Value<'_>) -> String {
    let ctx = value.ctx();
    let Some(error) = value.as_object() else {
        return text;
    };
    let Ok(stack) = error.get::<_, Value>("stack") else {
        ctx.catch(); // The plugin's own `stack` getter threw; drop that.
        return text;
    };
    let Some(stack) = stack.as_string().and_then(|stack| stack.to_string().ok()) else {
        return text;
    };
    let stack = stack.trim_end();
    if stack.is_empty() {
        return text;
    }
    match ctx.userdata::<SourceMap>() {
        Some(map) => format!("{text}\n{}", map.apply(stack, BUNDLE)),
        None => format!("{text}\n{stack}"),
    }
}
