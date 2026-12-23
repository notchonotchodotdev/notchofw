//! The QuickJS adapter (ADR 0005): one thread and one `rquickjs` runtime per plugin.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use notcho_core::clock::{Clock, SystemClock};
use rquickjs::context::intrinsic::{
    Date, Json, MapSet, Promise, Proxy, RegExp, RegExpCompiler, TypedArrays, WeakRef,
};
use rquickjs::convert::Coerced;
use rquickjs::function::This;
use rquickjs::promise::PromiseState;
use rquickjs::{Context, Ctx, Filter, FromJs, Module, Object, Persistent, Runtime, Value};

use crate::cpu::{CpuClock, ThreadCpuClock};
use crate::port::{Done, Failed, JobError, Sandbox, ScriptEngine};
use crate::timers::{Callback, Timers};

/// Every intrinsic except `Eval` (no compiler, so no `eval` or `new Function`), `Performance` and
/// `DOMException`, which spec §11.6 leaves out.
type SandboxIntrinsics = (
    Date,
    RegExpCompiler,
    RegExp,
    Json,
    Proxy,
    MapSet,
    TypedArrays,
    Promise,
    WeakRef,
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

/// How QuickJS reports a failed allocation when it can still allocate the error.
const OUT_OF_MEMORY: &str = "InternalError: out of memory";

/// The JS stack plus 1.5 MB of headroom for native and Rust frames (ADR 0005).
const THREAD_STACK: usize = STACK_LIMIT + 1536 * 1024;

/// The bundle's module name, as it shows in stack traces.
const BUNDLE: &str = "plugin.js";

/// Runs each plugin in its own `rquickjs` runtime on its own thread.
pub struct QuickJsEngine {
    cpu: Arc<dyn CpuClock>,
    clock: Arc<dyn Clock>,
}

impl QuickJsEngine {
    /// The engine, measuring CPU time with the OS's per-thread clock and timers on the system's.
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
        Self { cpu, clock }
    }
}

impl Default for QuickJsEngine {
    fn default() -> Self {
        Self::new()
    }
}

enum Message {
    Call(String, Done),
    /// Fire the timers that are due.
    Wake,
}

impl ScriptEngine for QuickJsEngine {
    fn start(&self, bundle: String, loaded: Done, failed: Failed) -> Box<dyn Sandbox> {
        let (messages, inbox) = mpsc::channel();
        let cpu = Arc::clone(&self.cpu);
        let clock = Arc::clone(&self.clock);
        thread::Builder::new()
            .name("notcho-plugin".to_owned())
            .stack_size(THREAD_STACK)
            .spawn(move || serve(&bundle, cpu, clock, loaded, failed, &inbox))
            .expect("the OS starts a plugin thread");
        Box::new(QuickJsSandbox(messages))
    }
}

struct QuickJsSandbox(mpsc::Sender<Message>);

impl Sandbox for QuickJsSandbox {
    fn call(&self, method: String, done: Done) {
        // The thread serves until this handle drops, so only a panic there could refuse the job.
        // shortcut: a panicking plugin thread drops its unanswered jobs; T-609 answers them.
        _ = self.0.send(Message::Call(method, done));
    }

    fn wake(&self) {
        _ = self.0.send(Message::Wake);
    }
}

/// The plugin thread's event loop: loads the bundle, then fires due timers and answers jobs until
/// the handle drops. Timers still armed then are dropped with the plugin.
fn serve(
    bundle: &str,
    cpu: Arc<dyn CpuClock>,
    clock: Arc<dyn Clock>,
    loaded: Done,
    mut failed: Failed,
    inbox: &mpsc::Receiver<Message>,
) {
    let (mut plugin, outcome) = match Plugin::load(bundle, cpu, Arc::clone(&clock)) {
        Ok(plugin) => (Some(plugin), Ok(())),
        Err(error) => (None, Err(error)),
    };
    loaded(outcome);
    loop {
        if plugin
            .as_ref()
            .is_some_and(|live| live.fire_due(&mut failed))
        {
            plugin = None; // Frees the heap now, not when the handle drops.
        }
        let wait = plugin
            .as_ref()
            .and_then(|live| live.timers.next_deadline())
            .map(|deadline| deadline.saturating_sub(clock.monotonic()));
        let Some(message) = receive(inbox, wait) else {
            return;
        };
        if let Message::Call(method, done) = message {
            let outcome = plugin
                .as_ref()
                .map_or(Err(JobError::Crashed), |live| live.call(&method));
            if outcome.as_ref().is_err_and(JobError::stops_sandbox) {
                plugin = None;
            }
            done(outcome);
        }
    }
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

/// A loaded plugin: its sandbox context, its definition, its timers and its CPU budget.
struct Plugin {
    // Declared first so it's released while its runtime still exists.
    definition: Persistent<Object<'static>>,
    timers: Rc<Timers>,
    context: Context,
    budget: Rc<Budget>,
}

impl Drop for Plugin {
    fn drop(&mut self) {
        // The timers hold JS values; the runtime must still exist when they're released.
        self.timers.clear();
    }
}

impl Plugin {
    fn load(bundle: &str, cpu: Arc<dyn CpuClock>, clock: Arc<dyn Clock>) -> Result<Self, JobError> {
        let runtime = Runtime::new().map_err(|_| JobError::OutOfMemory)?;
        runtime.set_memory_limit(HEAP_LIMIT);
        runtime.set_max_stack_size(STACK_LIMIT);
        let budget = Rc::new(Budget {
            cpu,
            started: Cell::new(Duration::ZERO),
            spent: Cell::new(false),
        });
        runtime.set_interrupt_handler(Some(Box::new({
            let budget = Rc::clone(&budget);
            move || budget.check()
        })));
        let bytecode = compile(&runtime, bundle)?;
        let context =
            Context::custom::<SandboxIntrinsics>(&runtime).map_err(|_| JobError::OutOfMemory)?;
        let timers = Rc::new(Timers::new(clock));
        let definition = budget.run(|| {
            context.with(|ctx| {
                restrict_globals(&ctx).map_err(|_| threw(&ctx))?;
                timers.install(&ctx).map_err(|_| threw(&ctx))?;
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
        })?;
        Ok(Self {
            definition,
            timers,
            context,
            budget,
        })
    }

    /// Runs each due timer as a job of its own and reports the ones that fail. Returns whether one
    /// stopped the sandbox; the timers due after it don't run.
    fn fire_due(&self, failed: &mut Failed) -> bool {
        let mut stopped = false;
        self.timers.fire_due(&mut |callback| {
            if stopped {
                return;
            }
            if let Err(error) = self.run(callback) {
                stopped = error.stops_sandbox();
                failed(error);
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

    fn call(&self, method: &str) -> Result<(), JobError> {
        self.budget.run(|| {
            self.context.with(|ctx| {
                let definition = self
                    .definition
                    .clone()
                    .restore(&ctx)
                    .expect("saved in this runtime");
                let value: Value = definition.get(method).map_err(|_| threw(&ctx))?;
                if value.is_undefined() {
                    return Ok(());
                }
                let Some(function) = value.as_function() else {
                    return Err(JobError::Threw(format!(
                        "TypeError: {method} is not a function"
                    )));
                };
                function
                    .call::<_, ()>((This(definition),))
                    .map_err(|_| threw(&ctx))?;
                drain(&ctx)
            })
        })
    }
}

/// One job's CPU budget, checked by the runtime's interrupt handler. QuickJS polls the handler
/// between bytecode instructions and in callbacks, so the job and the microtasks it drains are
/// covered, and its "interrupted" error can't be caught (ADR 0005).
struct Budget {
    cpu: Arc<dyn CpuClock>,
    started: Cell<Duration>,
    spent: Cell<bool>,
}

impl Budget {
    /// Runs `job` under a fresh budget.
    fn run<T>(&self, job: impl FnOnce() -> Result<T, JobError>) -> Result<T, JobError> {
        self.spent.set(false);
        self.started.set(self.cpu.thread_time());
        let outcome = job();
        if self.spent.get() {
            return Err(JobError::Interrupted);
        }
        outcome
    }

    /// The interrupt handler: whether the running job has used up its budget.
    fn check(&self) -> bool {
        let spent = self.cpu.thread_time().saturating_sub(self.started.get()) > CPU_BUDGET;
        self.spent.set(self.spent.get() || spent);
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
fn compile(runtime: &Runtime, bundle: &str) -> Result<Vec<u8>, JobError> {
    let compiler = Context::full(runtime).map_err(|_| JobError::OutOfMemory)?;
    compiler.with(|ctx| {
        Module::declare(ctx.clone(), BUNDLE, bundle)
            .and_then(|module| module.write(rquickjs::WriteOptions::default()))
            .map_err(|_| threw(&ctx))
    })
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
    match describe(exception) {
        text if text == OUT_OF_MEMORY => JobError::OutOfMemory,
        text => JobError::Threw(text),
    }
}

/// The exception as `String(value)` would show it.
fn describe(value: &Value<'_>) -> String {
    Coerced::<String>::from_js(value.ctx(), value.clone()).map_or_else(
        |_| {
            value.ctx().catch(); // toString threw; drop that too.
            "an exception that can't be shown as text".to_owned()
        },
        |text| text.0,
    )
}
