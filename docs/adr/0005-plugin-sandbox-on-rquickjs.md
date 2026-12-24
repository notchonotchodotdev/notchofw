# 0005. Plugin sandbox on rquickjs without the eval intrinsic

- **Status:** Accepted
- **Date:** 2026-12-22
- **Ticket:** NOT-10 (S-4)

## Context

Each plugin runs in its own QuickJS runtime on its own thread (spec §13.2). The limits are 64 MB heap, 512 KB stack and 50 ms CPU per job, including the microtasks the job triggers. `eval`, `new Function` and dynamic `import` are disabled, and the globals are exactly those in §11.6.

Spike S-4 tested `rquickjs` 0.15.0, which bundles QuickJS-NG, in a throwaway release-mode binary on macOS (Apple silicon). Each experiment ran on its own thread. A job compiles the source to module bytecode, runs it, then runs queued microtasks with `Ctx::drain_jobs` until the queue is empty or the budget is spent. The interrupt handler compares the thread's CPU time (`CLOCK_THREAD_CPUTIME_ID`) with the job's deadline.

**CPU limit (50 ms budget):**

| Code                                    | Result                               | CPU used |
| --------------------------------------- | ------------------------------------ | -------- |
| `for(;;){}`                             | interrupted                          | 50.0 ms  |
| the same loop inside `try … catch`      | interrupted; the `catch` never ran   | 50.0 ms  |
| the same loop inside `try … finally`    | interrupted; the `finally` never ran | 50.0 ms  |
| a microtask that queues itself forever  | interrupted                          | 50.1 ms  |
| an endless loop inside a microtask      | interrupted                          | 50.0 ms  |
| `for(;;) await 0` in an async function  | interrupted                          | 50.0 ms  |
| sorting 2 million numbers (native code) | interrupted                          | 51.9 ms  |
| catastrophic regex backtracking         | interrupted                          | 50.0 ms  |
| `for(;;) JSON.stringify(8 MB string)`   | interrupted (T-1812: then refused)   | 110 s    |
| `const f = () => setTimeout(f, 0)`      | never interrupted (T-1812: clamped)  | 100 %    |

The interrupt cannot be caught, so a plugin can't swallow it. After each interrupt the runtime still ran new jobs. The handler cost about 1.5 % on a tight loop (356 ms against 349 ms for 3 × 10⁷ iterations).

**Memory limit (64 MB):** growing arrays, `'x'.repeat(1e8)`, a 128 MB string and a 200 MB `ArrayBuffer` all failed with "out of memory". When the heap ran out while growing arrays, the exception was `null`, because there was no memory left to build an error. The runtime stayed usable, and memory came back once the plugin dropped its references. A new runtime uses about 155 KB.

**Stack limit (512 KB):** unbounded recursion, a recursion the plugin caught, `JSON.parse` and `JSON.stringify` of 100,000 nested levels, and a chain of 100,000 `Proxy` objects each failed with "Maximum call stack size exceeded", on 1 MB and on 2 MB threads. Deeply nested regex groups ran without trouble. Nothing crashed the process.

**Code generation:** a context created without the `Eval` intrinsic has no compiler at all. `eval`, indirect `eval`, `Function`, `new Function`, and the constructors reached through function, async function, generator and async generator prototypes all threw "eval is not supported". Dynamic `import()` and static `import` failed ("could not load module") because no module loader is set. `import.meta` is an empty object. RegExp and JSON still worked. The plugin's own code is compiled to bytecode in a second context in the same runtime, one that has `Eval`; plugin code never runs there.

**Threads:** 32 runtimes created and run at the same time on 32 threads took 44 ms in total. Creating and dropping one runtime with its contexts took 0.21 ms. Without the `parallel` feature a `Runtime` is not `Send`, so each runtime is created on the thread that uses it.

**Globals:** QuickJS-NG provides `queueMicrotask` natively, plus ES2023 built-ins such as `WeakRef`, `FinalizationRegistry`, `SharedArrayBuffer` and `Atomics`. It also provides `Iterator` (ES2025), and `performance` and `DOMException` when those intrinsics are added. Missing, so ours to provide: `console`, timers, `fetch`, `Headers`, `Request`, `Response`, `AbortController`, `AbortSignal`, `URL`, `URLSearchParams`, `TextEncoder`, `TextDecoder`, `atob`, `btoa`, `structuredClone` and `crypto`. `Intl` is absent, as §11.6 wants.

## Decision

We will build the sandbox on `rquickjs` pinned to `=0.15.0`, default features only.

- **Threads:** one plugin, one thread with a 2 MB stack (headroom over the 512 KB JS limit for native and Rust frames), one `Runtime` created on that thread.
- **Contexts:** a sandbox context made with `Context::custom` and every intrinsic except `Eval`, `Performance` and `DOMException`, and a compile context with `Eval`. The bundle and anything else the core runs are compiled to module bytecode in the compile context and loaded into the sandbox context. Plugin bundles must be a single file: `import` doesn't load anything.
- **Globals:** at context creation, delete every global the §11.6 allowlist doesn't name. With the intrinsics above, the extras are `Iterator`, `Float16Array`, `DisposableStack`, `AsyncDisposableStack`, `SuppressedError` (all newer than ES2023), `InternalError` (QuickJS-only) and the throwing `eval`. Removing `Iterator` was checked: iterator methods on prototypes still work, and so do the eval, CPU and memory cases. Newer methods on built-in prototypes stay; the SDK's `lib` file keeps plugins from using them. T-607 implements the missing globals.
- **Bytecode:** the sandbox only loads bytecode it has just compiled itself. Loading bytecode is `unsafe` and doesn't verify the bytes, so bytecode from a package or from disk is never loaded.
- **CPU:** one deadline per job, measured in thread CPU time. It covers evaluating the job and draining its microtasks with `drain_jobs`. The core stops draining when the deadline passes and counts an interrupt.
- **Memory:** `set_memory_limit(64 MB)` and `set_max_stack_size(512 KB)`. An out-of-memory error, including a `null` exception, is treated as a crash, so the plugin restarts with a fresh runtime rather than running on with a full heap.

## Alternatives considered

- **Deleting `eval` and `Function` from the globals with JavaScript**: rejected. The constructors stay reachable through the prototypes of ordinary, async and generator functions, so it leaks. Leaving out the intrinsic closes all eight routes at once.
- **Wall-clock budgets**: rejected. Another thread or the OS can preempt the plugin thread, which would charge the plugin for time it didn't use. Thread CPU time charges only the plugin's own work.
- **The `parallel` feature, with runtimes shared across threads**: not needed. One thread per plugin is the design, and `!Send` enforces it.

## Consequences

- T-601 (`ScriptEngine` port) wraps this: compile to bytecode, run a job under a budget, and report outcomes (ok, threw, interrupted, out of memory).
- T-602 gets an exact-globals test: the sandbox's global names equal the §11.6 list. T-603 and T-604 get the cases in the tables above. T-609 treats out of memory as a crash. T-607 implements the missing globals: `fetch`, timers, `console` and `crypto` through the bridge; `URL` and `URLSearchParams` backed by the WHATWG-compliant `url` crate; the rest is that ticket's call.
- Spec §13.2 records the mechanism. §11.6 is unchanged.
- A native builtin can overshoot the budget slightly (1.9 ms for a 2-million-element sort), because QuickJS checks the interrupt between bytecode instructions and inside callbacks.
- Found in T-603: QuickJS-NG makes every `InternalError` uncatchable, "out of memory" included, so a plugin can't catch running out of memory (the spike's caught cases were stack overflows, which are `RangeError`s). At 512 KB the JS stack holds about 500 frames of a trivial function when QuickJS is optimised, but only about 55 unoptimised, so the workspace builds `rquickjs-sys` with `opt-level = 3` in the dev profile too and tests see the shipped depth.
- Found in T-604: QuickJS has no way to drop queued jobs, so microtasks still queued when a job is interrupted (a promise chain that re-queues itself, say) run first in the plugin's next job and count against its budget. A chain like that keeps costing strikes until the plugin is suspended. On Windows the thread CPU time comes from `GetThreadTimes`, which advances in scheduler ticks (about 15.6 ms), so a job there can overrun by up to a tick.
- Not tested: Linux and Windows, and an Intel Mac. The `ScriptEngine` tests run on all three CI platforms and will catch differences.

**Amendment (T-603, CI on Windows):** with the 512 KB JS stack, plain recursion reached 492 levels on macOS but only 109 on Windows, where QuickJS built with MSVC uses about 4.5 times the stack per frame. So the stack limit is 2.5 MB on Windows (5 × 512 KB), on a thread of 4 MB (the limit plus the same 1.5 MB of headroom), giving plugins about the same depth, roughly 500 levels, on every platform. The `moderate_recursion_is_fine` test checks 400 levels everywhere and reports the depth it reached when it fails.

**Amendment (T-607, the web globals):** the web APIs of §11.6 (`URL`, `URLSearchParams`, `TextEncoder`, `TextDecoder`, `atob`, `btoa`, `structuredClone`, `crypto`, `AbortController`, `AbortSignal`, `Headers`) are written in JS (`crates/notcho-sandbox/src/web.js`), compiled with the bundle in the compile context and run in the sandbox context before it. Its default export gets an object of Rust functions that is never put on the globals: URL parsing and setters through `url` 2.5 (`quirks`, the WHATWG API, with IDNA for punycode), form-urlencoded parsing and serialising, UTF-8 encoding and decoding, and random bytes from `getrandom`. JS keeps the parts that are only data structures; Rust does the parts that must match a standard byte for byte. Plugins can tamper with the built-ins this JS uses, which only breaks their own globals: the natives validate their inputs and never panic. The sandbox's own setup now runs outside any job, so the interrupt handler ignores it and it isn't counted against the load's budget.

**Amendment (T-610, source maps):** source maps are decoded in the sandbox crate (`sourcemap.rs`, about 100 lines over `serde_json`, which the crate already uses), not with a dependency. `sourcemap` (Sentry) and `oxc_sourcemap` each bring several crates (Base64 SIMD, debug ids, URL handling, rustc-hash) for features the sandbox doesn't need: it only reads version 3 `sources` and `mappings` and looks up one position per stack frame. The decoder refuses anything malformed (bad Base64, values over 32 bits, segments of 2, 3 or 6 fields, negative positions) and never panics; index maps are not supported. The parsed map is kept as the runtime's userdata, so every description of a thrown value (a call, a timer, an unhandled rejection, the load) maps the same way; that needs an `unsafe impl JsLifetime`, sound because the map holds no JS values. Errors now carry their stack, read from the error's `stack` property; a `stack` the plugin made throw or not text is left out.

**Amendment (T-1812, CPU charged as used):** the NOT-260 audit found two ways past the per-job limit. QuickJS calls the interrupt handler only every 10,000 polls (`JS_INTERRUPT_COUNTER_INIT`, not settable through the API), and costly builtins poll once per call, so `for(;;) JSON.stringify(big)` with an 8 MB string ran 110 s before its interrupt; one strike per 110 s never reaches three in a minute. And a chain of `setTimeout(f, 0)` ran 5.7 million jobs in 2 s, each well under 50 ms. Now each job reads the thread CPU clock when it ends too: a job that used more than 50 ms counts as interrupted even if it finished, unless it ran out of memory. Every job's CPU time is charged to a bank of 1 s that refills at 500 ms a second (on the `Clock` port's monotonic time); while the plugin owes more than the bank, its jobs are refused as interrupted without running, each a strike, so the 110 s job is followed by a suspension within three jobs. Timeouts nested more than 5 timer callbacks deep wait at least 4 ms, as in browsers. Still open: a single job can run up to 10,000 times its costliest builtin before it is stopped (about 110 s at the 64 MB heap); stopping it sooner would need a patched QuickJS (a lower interrupt counter), revisit if that proves a problem in practice. (T-1824: rquickjs 0.15 has no setting for it either; `quickjs.c` defines `JS_INTERRUPT_COUNTER_INIT 10000` without `#ifndef` and keeps the counter in the private `JSContext`, so neither a build define nor the API can lower it; only a `[patch]` of `rquickjs-sys` can. Refused jobs are now their own `JobError::Refused`, still a strike.)
