//! The QuickJS adapter (ADR 0005): one thread and one `rquickjs` runtime per plugin.

use std::sync::mpsc;
use std::thread;

use rquickjs::context::intrinsic::{
    Date, Json, MapSet, Promise, Proxy, RegExp, RegExpCompiler, TypedArrays, WeakRef,
};
use rquickjs::convert::Coerced;
use rquickjs::function::This;
use rquickjs::promise::PromiseState;
use rquickjs::{Context, Ctx, Filter, FromJs, Module, Object, Persistent, Runtime, Value};

use crate::port::{Done, JobError, Sandbox, ScriptEngine};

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

/// JS stack limit per plugin (spec §13.2).
const STACK_LIMIT: usize = 512 * 1024;

/// How QuickJS reports a failed allocation when it can still allocate the error.
const OUT_OF_MEMORY: &str = "InternalError: out of memory";

/// Headroom over the 512 KB JS stack for native and Rust frames (ADR 0005).
const THREAD_STACK: usize = 2 * 1024 * 1024;

/// The bundle's module name, as it shows in stack traces.
const BUNDLE: &str = "plugin.js";

/// Runs each plugin in its own `rquickjs` runtime on its own thread.
#[derive(Debug, Default)]
pub struct QuickJsEngine;

impl QuickJsEngine {
    /// The engine.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

type Job = (String, Done);

impl ScriptEngine for QuickJsEngine {
    fn start(&self, bundle: String, loaded: Done) -> Box<dyn Sandbox> {
        let (jobs, inbox) = mpsc::channel::<Job>();
        thread::Builder::new()
            .name("notcho-plugin".to_owned())
            .stack_size(THREAD_STACK)
            .spawn(move || serve(&bundle, loaded, &inbox))
            .expect("the OS starts a plugin thread");
        Box::new(QuickJsSandbox(jobs))
    }
}

struct QuickJsSandbox(mpsc::Sender<Job>);

impl Sandbox for QuickJsSandbox {
    fn call(&self, method: String, done: Done) {
        // The thread serves until this handle drops, so only a panic there could refuse the job.
        // shortcut: a panicking plugin thread drops its unanswered jobs; T-609 answers them.
        _ = self.0.send((method, done));
    }
}

/// The plugin thread: loads the bundle, then answers jobs until the handle drops.
fn serve(bundle: &str, loaded: Done, inbox: &mpsc::Receiver<Job>) {
    let (mut plugin, outcome) = match Plugin::load(bundle) {
        Ok(plugin) => (Some(plugin), Ok(())),
        Err(error) => (None, Err(error)),
    };
    loaded(outcome);
    for (method, done) in inbox {
        let outcome = plugin
            .as_ref()
            .map_or(Err(JobError::Crashed), |live| live.call(&method));
        if outcome.as_ref().is_err_and(JobError::stops_sandbox) {
            plugin = None; // Frees the heap now, not when the handle drops.
        }
        done(outcome);
    }
}

/// A loaded plugin: its sandbox context and its definition.
struct Plugin {
    // Declared first so it's released while its runtime still exists.
    definition: Persistent<Object<'static>>,
    context: Context,
}

impl Plugin {
    fn load(bundle: &str) -> Result<Self, JobError> {
        let runtime = Runtime::new().map_err(|_| JobError::OutOfMemory)?;
        runtime.set_memory_limit(HEAP_LIMIT);
        runtime.set_max_stack_size(STACK_LIMIT);
        let bytecode = compile(&runtime, bundle)?;
        let context =
            Context::custom::<SandboxIntrinsics>(&runtime).map_err(|_| JobError::OutOfMemory)?;
        let definition = context.with(|ctx| {
            restrict_globals(&ctx).map_err(|_| threw(&ctx))?;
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
        })?;
        Ok(Self {
            definition,
            context,
        })
    }

    fn call(&self, method: &str) -> Result<(), JobError> {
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
