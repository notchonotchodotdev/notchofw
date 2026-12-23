//! Sandbox globals (spec §11.6, §13.2, ADR 0005): exactly the allowlist, and no way to compile code.

mod common;

use common::{load, threw};
use notcho_sandbox::{JobError, QuickJsEngine};

fn load_quickjs(bundle: &str) -> Result<(), JobError> {
    load(&QuickJsEngine::new(), bundle).1
}

/// The ES2023 built-ins QuickJS-NG provides, plus `queueMicrotask`, the timers and the web APIs of
/// T-607, `console` (T-608) and `fetch` with `Request` and `Response` (T-903a).
const GLOBALS: &[&str] = &[
    "AbortController",
    "AbortSignal",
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
    "Headers",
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
    "Request",
    "Response",
    "Set",
    "SharedArrayBuffer",
    "String",
    "Symbol",
    "SyntaxError",
    "TextDecoder",
    "TextEncoder",
    "TypeError",
    "URIError",
    "URL",
    "URLSearchParams",
    "Uint16Array",
    "Uint32Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "WeakMap",
    "WeakRef",
    "WeakSet",
    "atob",
    "btoa",
    "clearInterval",
    "clearTimeout",
    "console",
    "crypto",
    "decodeURI",
    "decodeURIComponent",
    "encodeURI",
    "encodeURIComponent",
    "escape",
    "fetch",
    "globalThis",
    "isFinite",
    "isNaN",
    "parseFloat",
    "parseInt",
    "queueMicrotask",
    "setInterval",
    "setTimeout",
    "structuredClone",
    "undefined",
    "unescape",
];

#[test]
fn the_globals_are_exactly_the_allowlist() {
    let want = GLOBALS
        .iter()
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(",");
    let bundle = format!(
        "const want = [{want}];
         const got = Object.getOwnPropertyNames(globalThis);
         const extra = got.filter((name) => !want.includes(name));
         const missing = want.filter((name) => !got.includes(name));
         if (extra.length || missing.length) throw new Error(`extra: ${{extra}}; missing: ${{missing}}`);
         const symbols = Object.getOwnPropertySymbols(globalThis);
         if (symbols.length !== 1 || symbols[0] !== Symbol.toStringTag) throw new Error('symbols');
         export default {{}};"
    );
    assert_eq!(load_quickjs(&bundle), Ok(()));
}

#[test]
fn intl_and_newer_or_engine_only_globals_are_absent() {
    for name in [
        "Intl",
        "eval",
        "Iterator",
        "Float16Array",
        "DisposableStack",
        "AsyncDisposableStack",
        "SuppressedError",
        "InternalError",
        "performance",
        "DOMException",
        "require",
        "process",
        "Deno",
        "Bun",
        "window",
        "document",
    ] {
        let bundle =
            format!("if ('{name}' in globalThis) throw new Error('present'); export default {{}};");
        assert_eq!(load_quickjs(&bundle), Ok(()), "{name}");
    }
}

#[test]
fn every_route_to_compiling_code_throws() {
    let routes = [
        ("eval('1')", "ReferenceError: eval is not defined"),
        ("(0, eval)('1')", "ReferenceError: eval is not defined"),
        ("globalThis.eval('1')", "TypeError: not a function"),
        ("Function('return 1')()", "eval is not supported"),
        ("new Function('return 1')()", "eval is not supported"),
        (
            "Function.prototype.constructor('return 1')()",
            "eval is not supported",
        ),
        (
            "(() => {}).constructor('return 1')()",
            "eval is not supported",
        ),
        (
            "(async () => {}).constructor('return 1')()",
            "eval is not supported",
        ),
        (
            "(function* () {}).constructor('return 1')()",
            "eval is not supported",
        ),
        (
            "(async function* () {}).constructor('return 1')()",
            "eval is not supported",
        ),
        (
            "globalThis.constructor.constructor('return this')()",
            "eval is not supported",
        ),
        (
            "Reflect.construct(Function, ['return 1'])()",
            "eval is not supported",
        ),
        (
            "new RegExp('a').constructor.constructor('return 1')()",
            "eval is not supported",
        ),
    ];
    for (route, error) in routes {
        let message = threw(load_quickjs(&format!("{route}; export default {{}};")));
        assert!(message.contains(error), "{route}: {message}");
    }
}

#[test]
fn modules_cannot_be_imported() {
    let message = threw(load_quickjs(
        "await import('./other.js'); export default {};",
    ));
    assert!(message.contains("could not load module"), "{message}");
    let message = threw(load_quickjs(
        "import x from './other.js'; export default x;",
    ));
    assert!(message.contains("could not load module"), "{message}");
    let message = threw(load_quickjs(
        "import x from 'data:text/javascript,export default {}'; export default x;",
    ));
    assert!(message.contains("could not load module"), "{message}");
}

#[test]
fn import_meta_is_empty() {
    let bundle = "if (Reflect.ownKeys(import.meta).length) throw new Error('import.meta has keys');
        export default {};";
    assert_eq!(load_quickjs(bundle), Ok(()));
}

#[test]
fn code_still_runs_without_a_compiler() {
    let bundle = "if (!/a+/.test('caa')) throw new Error('regexp');
        if (JSON.parse('{\"a\":[1]}').a[0] !== 1) throw new Error('json');
        if ([...[3, 1, 2].values()].sort().join() !== '1,2,3') throw new Error('iterators');
        export default {};";
    assert_eq!(load_quickjs(bundle), Ok(()));
}

#[test]
fn tampering_with_built_ins_does_not_reach_the_sandbox_itself() {
    let (plugin, loaded) = load(
        &QuickJsEngine::new(),
        "Object.defineProperty(Object.prototype, 'default', { get() { throw new Error('default'); } });
         Object.defineProperty(Object.prototype, 'ping', { get() { throw new Error('proto'); } });
         Promise.prototype.then = function () { throw new Error('then'); };
         Function.prototype.call = function () { throw new Error('call'); };
         Function.prototype.apply = function () { throw new Error('apply'); };
         Object.setPrototypeOf(globalThis, null);
         await null;
         export default { ping() {} };",
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(common::call(&*plugin, "ping"), Ok(()));
}
