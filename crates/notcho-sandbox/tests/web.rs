//! The standard web globals (spec §11.6, ADR 0005), WPT-style: each test runs a table of cases
//! inside the sandbox and fails with the first one that doesn't hold.

mod common;

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use common::{call, load, threw};
use notcho_core::clock::VirtualClock;
use notcho_sandbox::{QuickJsEngine, ThreadCpuClock};

/// Assertion helpers the cases use: `eq` compares by `Object.is`, or by JSON for objects;
/// `throws` expects `f` to throw an error named `name` and returns it.
const HELPERS: &str = "
const show = (v) => typeof v === 'string' || (typeof v === 'object' && v !== null) ? JSON.stringify(v) : String(v);
const eq = (actual, want, what) => {
  const same = typeof want === 'object' && want !== null ? JSON.stringify(actual) === JSON.stringify(want) : Object.is(actual, want);
  if (!same) throw new Error(`${what}: got ${show(actual)}, want ${show(want)}`);
};
const throws = (f, name, what) => {
  try { f(); } catch (e) {
    if (e?.name !== name) throw new Error(`${what}: threw ${e?.name}: ${e?.message}, want ${name}`);
    return e;
  }
  throw new Error(`${what}: did not throw`);
};
const bytes = (view) => Array.from(new Uint8Array(view.buffer ?? view, view.byteOffset ?? 0, view.byteLength));
";

/// Loads `cases` after the helpers and expects them all to hold.
fn holds(cases: &str) {
    let bundle = format!("{HELPERS}\n{cases}\nexport default {{}};");
    assert_eq!(load(&QuickJsEngine::new(), &bundle).1, Ok(()));
}

// ---- URL --------------------------------------------------------------------------------------------

#[test]
fn url_resolves_relative_references_against_a_base() {
    holds(
        "for (const [input, base, href] of [
           ['b/c', 'http://a/x/y', 'http://a/x/b/c'],
           ['../d', 'http://a/b/c/', 'http://a/b/d'],
           ['./', 'http://a/b/c', 'http://a/b/'],
           ['//other/p', 'https://a/', 'https://other/p'],
           ['?q', 'http://a/b?x#y', 'http://a/b?q'],
           ['#h', 'http://a/b?x', 'http://a/b?x#h'],
           ['', 'http://a/b?x#y', 'http://a/b?x'],
           ['/../../x', 'http://a/b/c', 'http://a/x'],
           ['https://other/', 'http://a/', 'https://other/'],
           ['b', new URL('http://a/x/'), 'http://a/x/b'],
         ]) {
           eq(new URL(input, base).href, href, `${input} against ${base}`);
         }
         eq(new URL('HTTP://Example.COM:80/a/./b/../c').href, 'http://example.com/a/c', 'normalised');
         throws(() => new URL('/x'), 'TypeError', 'relative without a base');
         throws(() => new URL('x', 'not a url'), 'TypeError', 'bad base');
         throws(() => new URL('http://exa mple.com/'), 'TypeError', 'space in host');
         throws(() => new URL(), 'TypeError', 'no argument');",
    );
}

#[test]
fn url_parses_ipv6_and_ipv4_hosts() {
    holds(
        "const v6 = new URL('http://[::1]:8080/p');
         eq(v6.hostname, '[::1]', 'hostname');
         eq(v6.host, '[::1]:8080', 'host');
         eq(v6.port, '8080', 'port');
         eq(new URL('http://[0:0:0:0:0:0:0:1]/').host, '[::1]', 'compressed');
         eq(new URL('http://[2001:DB8::1]/').host, '[2001:db8::1]', 'lower case');
         eq(new URL('http://[::ffff:192.168.0.1]/').host, '[::ffff:c0a8:1]', 'embedded v4');
         throws(() => new URL('http://[::1/'), 'TypeError', 'unclosed');
         throws(() => new URL('http://[1::2::3]/'), 'TypeError', 'two ::');
         throws(() => new URL('http://[1:2:3:4:5:6:7:8:9]/'), 'TypeError', 'nine pieces');
         eq(new URL('http://0x7f.1/').host, '127.0.0.1', 'hex v4');
         eq(new URL('http://2130706433/').host, '127.0.0.1', 'decimal v4');
         throws(() => new URL('http://1.2.3.256/'), 'TypeError', 'v4 out of range');",
    );
}

#[test]
fn url_converts_unicode_hosts_to_punycode() {
    holds(
        "eq(new URL('https://bücher.example/').hostname, 'xn--bcher-kva.example', 'idna');
         eq(new URL('https://xn--bcher-kva.example/').hostname, 'xn--bcher-kva.example', 'already ascii');
         eq(new URL('https://BÜCHER.example/').hostname, 'xn--bcher-kva.example', 'case folded');
         eq(new URL('https://例え.テスト/').hostname, 'xn--r8jz45g.xn--zckzah', 'japanese');
         eq(new URL('https://example.com./').hostname, 'example.com.', 'trailing dot');
         throws(() => new URL('https://a\\u00ADb\\u200B.\\uFFFF/'), 'TypeError', 'bad code point');",
    );
}

#[test]
fn url_components_read_and_write() {
    holds(
        "const url = new URL('https://user:pw@example.com:8443/a/b?x=1#frag');
         eq([url.protocol, url.username, url.password, url.host, url.hostname, url.port, url.pathname, url.search, url.hash],
            ['https:', 'user', 'pw', 'example.com:8443', 'example.com', '8443', '/a/b', '?x=1', '#frag'], 'parts');
         eq(url.origin, 'https://example.com:8443', 'origin');
         eq(String(url), url.href, 'toString');
         eq(url.toJSON(), url.href, 'toJSON');
         eq(JSON.stringify({ url }), `{\"url\":\"${url.href}\"}`, 'in JSON');
         url.pathname = 'a b';
         eq(url.pathname, '/a%20b', 'pathname set');
         url.search = 'q=1 2';
         eq(url.search, '?q=1%202', 'search set');
         url.hash = 'top';
         eq(url.hash, '#top', 'hash set');
         url.port = '443';
         eq(url.port, '', 'default port dropped');
         url.port = '99999';
         eq(url.port, '', 'invalid port ignored');
         url.hostname = 'other.org';
         url.username = 'me';
         url.password = '';
         url.protocol = 'http';
         eq(url.href, 'http://me@other.org/a%20b?q=1%202#top', 'after sets');
         url.host = 'h.org:81';
         eq(url.host, 'h.org:81', 'host set');
         url.search = '';
         url.hash = '';
         eq(url.href, 'http://me@h.org:81/a%20b', 'cleared');
         url.href = 'https://new.example/';
         eq(url.host, 'new.example', 'href set');
         throws(() => { url.href = 'nope'; }, 'TypeError', 'bad href');
         eq(new URL('data:text/plain,hi').origin, 'null', 'opaque origin');
         eq(new URL('mailto:a@b.c').pathname, 'a@b.c', 'mailto');
         eq(URL.canParse('x', 'http://a/'), true, 'canParse');
         eq(URL.canParse('x'), false, 'canParse without base');
         eq(URL.parse('x'), null, 'parse fails');
         eq(URL.parse('/y', 'http://a/b').href, 'http://a/y', 'parse');
         eq(Object.prototype.toString.call(url), '[object URL]', 'tag');",
    );
}

#[test]
fn url_search_params_stay_in_step_with_the_url() {
    holds(
        "const url = new URL('http://a/?x=1&y=2');
         const params = url.searchParams;
         eq(params === url.searchParams, true, 'same object');
         eq(params.get('x'), '1', 'read');
         params.append('z', 'a b');
         eq(url.search, '?x=1&y=2&z=a+b', 'append updates url');
         params.delete('x');
         eq(url.href, 'http://a/?y=2&z=a+b', 'delete updates url');
         url.search = '?k=v';
         eq([...params], [['k', 'v']], 'url updates params');
         params.delete('k');
         eq(url.href, 'http://a/', 'empty params drop the ?');
         url.href = 'http://b/?n=1';
         eq(params.get('n'), '1', 'href updates params');",
    );
}

// ---- URLSearchParams --------------------------------------------------------------------------------

#[test]
fn url_search_params_parse_and_serialise_form_encoding() {
    holds(
        "const p = new URLSearchParams('?a=1&b=2&a=3&c&=e&d=%zz&e=x+y%20z&&f=%C3%A9');
         eq(p.getAll('a'), ['1', '3'], 'getAll');
         eq(p.get('c'), '', 'no value');
         eq(p.get(''), 'e', 'empty name');
         eq(p.get('d'), '%zz', 'bad escape kept');
         eq(p.get('e'), 'x y z', 'plus and %20');
         eq(p.get('f'), 'é', 'utf-8');
         eq(p.get('missing'), null, 'missing');
         eq(p.size, 8, 'size');
         eq(new URLSearchParams({ a: '1', b: 2 }).toString(), 'a=1&b=2', 'record');
         eq(new URLSearchParams([['a', '1'], ['a', '2']]).toString(), 'a=1&a=2', 'pairs');
         eq(new URLSearchParams(new URLSearchParams('q=1')).toString(), 'q=1', 'copy');
         eq(new URLSearchParams().toString(), '', 'empty');
         throws(() => new URLSearchParams([['a']]), 'TypeError', 'short pair');
         throws(() => new URLSearchParams([['a', 'b', 'c']]), 'TypeError', 'long pair');
         const s = new URLSearchParams();
         s.append('sp ace', 'a&b=c');
         s.append('é', '*-._~!');
         eq(s.toString(), 'sp+ace=a%26b%3Dc&%C3%A9=*-._%7E%21', 'serialised');
         s.set('sp ace', 'one');
         eq(s.getAll('sp ace'), ['one'], 'set');
         eq([s.has('é'), s.has('é', 'x'), s.has('é', '*-._~!')], [true, false, true], 'has');
         const d = new URLSearchParams('a=1&a=2&b=1');
         d.delete('a', '2');
         eq(d.toString(), 'a=1&b=1', 'delete with value');
         d.set('b', '2');
         d.set('new', '3');
         eq(d.toString(), 'a=1&b=2&new=3', 'set existing and new');
         const sorted = new URLSearchParams('z=1&a=2&z=0&\\uFFFD=3&🌈=4');
         sorted.sort();
         eq([...sorted.keys()], ['a', 'z', 'z', '🌈', '\\uFFFD'], 'sorted by code units');
         eq([...sorted.values()].slice(1, 3), ['1', '0'], 'stable');
         const seen = [];
         new URLSearchParams('a=1&b=2').forEach((v, k, all) => seen.push(k + v, all.size));
         eq(seen, ['a1', 2, 'b2', 2], 'forEach');
         eq([...new URLSearchParams('a=1').entries()], [['a', '1']], 'entries');
         eq(String(new URLSearchParams('a=\\uD800')), 'a=%EF%BF%BD', 'lone surrogate');
         throws(() => p.append('only'), 'TypeError', 'missing argument');",
    );
}

// ---- TextEncoder / TextDecoder ----------------------------------------------------------------------

#[test]
fn text_encoder_writes_utf8() {
    holds(
        "const enc = new TextEncoder();
         eq(enc.encoding, 'utf-8', 'encoding');
         eq(bytes(enc.encode('a€😀')), [97, 226, 130, 172, 240, 159, 152, 128], 'encode');
         eq(enc.encode() instanceof Uint8Array, true, 'Uint8Array');
         eq(enc.encode().length, 0, 'nothing');
         eq(bytes(enc.encode('\\uD800x\\uDC00')), [239, 191, 189, 120, 239, 191, 189], 'lone surrogates');
         eq(bytes(enc.encode(12)), [49, 50], 'coerced');
         const target = new Uint8Array(4);
         eq(enc.encodeInto('aé€', target), { read: 2, written: 3 }, 'encodeInto stops at a whole character');
         eq(bytes(target), [97, 195, 169, 0], 'encodeInto bytes');
         eq(enc.encodeInto('😀', new Uint8Array(4)), { read: 2, written: 4 }, 'surrogate pair reads 2');
         throws(() => enc.encodeInto('a', [0]), 'TypeError', 'not a Uint8Array');",
    );
}

#[test]
fn text_decoder_reads_utf8() {
    holds(
        "const dec = new TextDecoder();
         eq([dec.encoding, dec.fatal, dec.ignoreBOM], ['utf-8', false, false], 'defaults');
         eq(dec.decode(new Uint8Array([226, 130, 172])), '€', 'Uint8Array');
         eq(dec.decode(new Uint8Array([104, 105]).buffer), 'hi', 'ArrayBuffer');
         eq(dec.decode(new DataView(new Uint8Array([0, 104, 105]).buffer, 1)), 'hi', 'DataView with offset');
         eq(dec.decode(new Uint16Array([0x6968])), 'hi', 'other typed array');
         eq(dec.decode(), '', 'nothing');
         eq(dec.decode(new Uint8Array([0xff, 0x61, 0xe2, 0x82])), '\\uFFFDa\\uFFFD', 'replacement');
         eq(dec.decode(new Uint8Array([0xef, 0xbb, 0xbf, 0x61])), 'a', 'BOM dropped');
         eq(new TextDecoder('utf-8', { ignoreBOM: true }).decode(new Uint8Array([0xef, 0xbb, 0xbf])), '\\uFEFF', 'BOM kept');
         const fatal = new TextDecoder('utf-8', { fatal: true });
         eq(fatal.fatal, true, 'fatal');
         throws(() => fatal.decode(new Uint8Array([0xc3])), 'TypeError', 'fatal on bad input');
         eq(fatal.decode(new Uint8Array([0x61])), 'a', 'fatal on good input');
         const s = new TextDecoder();
         eq(s.decode(new Uint8Array([0xef, 0xbb]), { stream: true }), '', 'partial BOM');
         eq(s.decode(new Uint8Array([0xbf, 0xe2, 0x82]), { stream: true }), '', 'partial char');
         eq(s.decode(new Uint8Array([0xac, 0x61]), { stream: true }), '€a', 'completed');
         eq(s.decode(new Uint8Array([0xf0, 0x9f])), '\\uFFFD', 'flushed at the end');
         eq(s.decode(new Uint8Array([0xef, 0xbb, 0xbf])), '', 'a new stream drops its BOM again');
         eq(s.decode(new Uint8Array([0xff, 0xe2]), { stream: true }), '\\uFFFD', 'bad byte, then a partial char');
         eq(s.decode(new Uint8Array([0x82, 0xac])), '€', 'completed after a bad byte');
         eq(s.decode(undefined, { stream: true }), '', 'nothing, streaming');
         eq(s.decode(new Uint8Array([0x61, 0xff]), { stream: true }), 'a\\uFFFD', 'a bad byte at the end is not kept');
         eq(s.decode(), '', 'nothing kept');
         for (const label of ['utf8', ' UTF-8 ', 'unicode-1-1-utf-8', 'x-unicode20utf8']) eq(new TextDecoder(label).encoding, 'utf-8', label);
         throws(() => new TextDecoder('latin1'), 'RangeError', 'other encodings');
         throws(() => dec.decode('text'), 'TypeError', 'not bytes');",
    );
}

// ---- atob / btoa ------------------------------------------------------------------------------------

#[test]
fn base64_round_trips_and_rejects_bad_input() {
    holds(
        "eq(btoa('hello'), 'aGVsbG8=', 'btoa');
         eq(btoa('hi'), 'aGk=', 'one pad');
         eq(btoa('abc'), 'YWJj', 'no pad');
         eq(btoa(''), '', 'empty');
         eq(btoa('\\xff\\xfe'), '//4=', 'high bytes');
         eq(btoa(undefined), 'dW5kZWZpbmVk', 'coerced');
         throws(() => btoa('€'), 'InvalidCharacterError', 'outside Latin-1');
         eq(atob('aGVsbG8='), 'hello', 'atob');
         eq(atob(' aGVs\\nbG8 '), 'hello', 'whitespace');
         eq(atob('aGVsbG8'), 'hello', 'no padding');
         eq(atob('aGk='), 'hi', 'one pad');
         eq(atob('//4='), '\\xff\\xfe', 'high bytes back');
         eq(atob(''), '', 'empty');
         for (const bad of ['a', 'aGVsbG8==', 'ab=c', '@@@@', 'aGVsbG8=a', '====', 'ab==='])
           throws(() => atob(bad), 'InvalidCharacterError', `atob(${bad})`);
         throws(() => atob(), 'TypeError', 'no argument');
         throws(() => btoa(), 'TypeError', 'no argument');",
    );
}

// ---- structuredClone --------------------------------------------------------------------------------

#[test]
fn structured_clone_copies_deeply_and_keeps_cycles() {
    holds(
        "const a = { n: 1, list: [1, { x: 2 }] };
         a.self = a;
         a.list.push(a.list);
         const c = structuredClone(a);
         eq(c !== a && c.self === c && c.list[2] === c.list && c.list[1] !== a.list[1], true, 'cycles');
         eq(c.list[1].x, 2, 'nested');
         const key = { k: 1 };
         const m = structuredClone(new Map([[key, key], ['s', new Set([1, key])]]));
         const [k2] = m.keys();
         eq(m.get(k2) === k2 && k2 !== key && m.get('s').has(1), true, 'Map and Set');
         const d = new Date(5);
         eq(structuredClone(d) !== d && structuredClone(d).getTime() === 5, true, 'Date');
         const r = structuredClone(/a+/gi);
         eq([r.source, r.flags, r instanceof RegExp], ['a+', 'gi', true], 'RegExp');
         const buf = new Uint8Array([1, 2, 3]);
         const two = structuredClone({ x: buf, y: new Uint8Array(buf.buffer, 1) });
         eq(two.x.buffer === two.y.buffer && two.x.buffer !== buf.buffer && two.y[0] === 2, true, 'shared buffers stay shared');
         eq(bytes(structuredClone(new DataView(buf.buffer, 2))), [3], 'DataView');
         eq(structuredClone(10n), 10n, 'BigInt');
         eq(typeof structuredClone(Object(1)), 'object', 'boxed');
         eq(structuredClone(Object('s')).valueOf(), 's', 'boxed string');
         const err = structuredClone(new RangeError('bad'));
         eq([err instanceof RangeError, err.message], [true, 'bad'], 'Error');
         eq(structuredClone(new Error('plain')).constructor, Error, 'plain Error');
         class Point { constructor() { this.x = 1; } get y() { return 2; } }
         const p = structuredClone(new Point());
         eq([Object.getPrototypeOf(p) === Object.prototype, p.x, p.y], [true, 1, undefined], 'class instance becomes plain');
         const sparse = structuredClone([1, , 3]);
         eq([sparse.length, 1 in sparse], [3, false], 'sparse');
         for (const v of [undefined, null, 0, -0, NaN, 'x', true]) eq(structuredClone(v), v, String(v));",
    );
}

#[test]
fn structured_clone_refuses_what_it_cannot_copy() {
    holds(
        "for (const [v, what] of [
           [() => {}, 'function'],
           [{ f() {} }, 'method'],
           [Symbol('s'), 'symbol'],
           [{ s: Symbol() }, 'nested symbol'],
           [Object(Symbol()), 'boxed symbol'],
           [new WeakMap(), 'WeakMap'],
           [new WeakSet(), 'WeakSet'],
           [Promise.resolve(), 'Promise'],
           [new WeakRef({}), 'WeakRef'],
         ]) throws(() => structuredClone(v), 'DataCloneError', what);
         throws(() => structuredClone(), 'TypeError', 'no argument');
         throws(() => structuredClone(1, { transfer: [new ArrayBuffer(1)] }), 'DataCloneError', 'transfer');
         eq(structuredClone(1, { transfer: [] }), 1, 'empty transfer');",
    );
}

// ---- crypto -----------------------------------------------------------------------------------------

#[test]
fn crypto_fills_integer_arrays_up_to_64_kib() {
    holds(
        "eq(Object.keys(crypto).sort(), ['getRandomValues', 'randomUUID'], 'only these');
         const a = new Uint8Array(64);
         eq(crypto.getRandomValues(a), a, 'returns its argument');
         eq(a.some((b) => b !== 0), true, 'filled');
         const view = new Uint8Array(new ArrayBuffer(8), 2, 4);
         crypto.getRandomValues(view);
         eq(new Uint8Array(view.buffer, 0, 2).every((b) => b === 0) && new Uint8Array(view.buffer, 6).every((b) => b === 0), true, 'only the view');
         for (const T of [Int8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, BigInt64Array, BigUint64Array])
           crypto.getRandomValues(new T(2));
         crypto.getRandomValues(new Uint8Array(65536));
         crypto.getRandomValues(new Uint8Array(0));
         throws(() => crypto.getRandomValues(new Uint8Array(65537)), 'QuotaExceededError', 'over 64 KiB');
         throws(() => crypto.getRandomValues(new Uint32Array(16385)), 'QuotaExceededError', 'over 64 KiB in u32');
         throws(() => crypto.getRandomValues(new Float32Array(1)), 'TypeMismatchError', 'floats');
         throws(() => crypto.getRandomValues(new DataView(new ArrayBuffer(1))), 'TypeMismatchError', 'DataView');
         throws(() => crypto.getRandomValues([1]), 'TypeError', 'not a typed array');",
    );
}

#[test]
fn crypto_random_uuids_are_version_4_and_distinct() {
    holds(
        "const ids = new Set();
         for (let i = 0; i < 100; i++) {
           const id = crypto.randomUUID();
           if (!/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(id)) throw new Error(id);
           ids.add(id);
         }
         eq(ids.size, 100, 'distinct');",
    );
}

// ---- AbortController / AbortSignal ------------------------------------------------------------------

#[test]
fn abort_controller_signals_once() {
    holds(
        "const c = new AbortController();
         const s = c.signal;
         eq([s.aborted, s.reason], [false, undefined], 'fresh');
         s.throwIfAborted();
         const log = [];
         s.onabort = (e) => log.push('on:' + e.type);
         const listener = (e) => log.push('listener:' + (e.target === s));
         s.addEventListener('abort', listener);
         s.addEventListener('abort', listener);
         s.addEventListener('abort', () => log.push('removed'));
         const removed = () => log.push('gone');
         s.addEventListener('abort', removed);
         s.removeEventListener('abort', removed);
         s.addEventListener('other', () => log.push('other'));
         s.addEventListener('abort', { handleEvent: () => log.push('object') });
         s.addEventListener('abort', null);
         c.abort();
         c.abort('again');
         eq(log, ['on:abort', 'listener:true', 'removed', 'object'], 'each listener once');
         eq([s.aborted, s.reason.name, s.reason instanceof Error], [true, 'AbortError', true], 'default reason');
         eq(throws(() => s.throwIfAborted(), 'AbortError', 'throwIfAborted'), s.reason, 'throws its reason');
         const r = new AbortController();
         r.abort('why');
         eq(r.signal.reason, 'why', 'custom reason');
         eq([AbortSignal.abort().reason.name, AbortSignal.abort(5).reason], ['AbortError', 5], 'AbortSignal.abort');
         throws(() => new AbortSignal(), 'TypeError', 'no constructor');
         eq(c.signal instanceof AbortSignal, true, 'instanceof');",
    );
}

#[test]
fn a_throwing_abort_listener_is_reported_after_the_others_run() {
    let (plugin, loaded) = load(
        &QuickJsEngine::new(),
        "let ran = false;
         export default {
           go() {
             const c = new AbortController();
             c.signal.addEventListener('abort', () => { throw new Error('listener'); });
             c.signal.addEventListener('abort', () => { ran = true; });
             c.abort();
           },
           check() { if (!ran) throw new Error('the second listener did not run'); },
         };",
    );
    assert_eq!(loaded, Ok(()));
    assert_eq!(threw(call(&*plugin, "go")), "Error: listener");
    assert_eq!(call(&*plugin, "check"), Ok(()));
}

#[test]
fn abort_signal_any_follows_the_first_to_abort() {
    holds(
        "const a = new AbortController();
         const b = new AbortController();
         const any = AbortSignal.any([a.signal, b.signal]);
         let fired = 0;
         any.addEventListener('abort', () => fired++);
         b.abort('b');
         a.abort('a');
         eq([any.aborted, any.reason, fired], [true, 'b', 1], 'first wins');
         eq(AbortSignal.any([AbortSignal.abort('done')]).reason, 'done', 'already aborted');
         eq(AbortSignal.any([]).aborted, false, 'none');
         throws(() => AbortSignal.any([{}]), 'TypeError', 'not signals');",
    );
}

#[test]
fn abort_signal_timeout_aborts_on_the_timer() {
    let clock = Arc::new(VirtualClock::new(SystemTime::UNIX_EPOCH));
    let engine = QuickJsEngine::with_clocks(Arc::new(ThreadCpuClock), clock.clone());
    let (plugin, loaded) = load(
        &engine,
        &format!(
            "{HELPERS}
             const s = AbortSignal.timeout(50);
             export default {{
               before() {{ eq(s.aborted, false, 'before'); }},
               after() {{ eq([s.aborted, s.reason.name], [true, 'TimeoutError'], 'after'); }},
             }};"
        ),
    );
    assert_eq!(loaded, Ok(()));
    clock.advance(Duration::from_millis(49));
    plugin.wake();
    assert_eq!(call(&*plugin, "before"), Ok(()));
    clock.advance(Duration::from_millis(1));
    plugin.wake();
    assert_eq!(call(&*plugin, "after"), Ok(()));
}

// ---- Headers ----------------------------------------------------------------------------------------

#[test]
fn headers_are_case_insensitive_and_sorted() {
    holds(
        "const h = new Headers({ 'Content-Type': 'text/plain', Accept: 'a' });
         eq(h.get('content-type'), 'text/plain', 'case-insensitive');
         h.append('ACCEPT', 'b');
         eq(h.get('accept'), 'a, b', 'combined');
         h.set('accept', 'c');
         eq(h.get('Accept'), 'c', 'set replaces');
         eq([h.has('accept'), h.has('nope'), h.get('nope')], [true, false, null], 'has/get');
         h.delete('Accept');
         eq(h.has('accept'), false, 'deleted');
         h.append('x-b', '1');
         h.append('Set-Cookie', 'a=1');
         h.append('set-cookie', 'b=2');
         h.append('x-a', ' padded\\t');
         h.set('x-new', 'n');
         h.delete('x-new');
         eq([...h], [['content-type', 'text/plain'], ['set-cookie', 'a=1'], ['set-cookie', 'b=2'], ['x-a', 'padded'], ['x-b', '1']], 'sorted, cookies apart');
         eq(h.get('set-cookie'), 'a=1, b=2', 'get joins cookies');
         eq(h.getSetCookie(), ['a=1', 'b=2'], 'getSetCookie');
         eq([...h.keys()].length, 5, 'keys');
         eq([...h.values()][0], 'text/plain', 'values');
         eq([...new Headers(h).entries()], [...h.entries()], 'copy');
         eq([...new Headers([['a', '1'], ['A', '2']])], [['a', '1, 2']], 'pairs');
         eq([...new Headers()], [], 'empty');
         const seen = [];
         new Headers({ b: '2', a: '1' }).forEach((v, k, all) => seen.push(k + v, all instanceof Headers));
         eq(seen, ['a1', true, 'b2', true], 'forEach');
         for (const bad of ['a b', '', 'a:b', 'é', '(x)']) throws(() => h.set(bad, 'v'), 'TypeError', `name ${bad}`);
         for (const bad of ['a\\nb', 'a\\rb', 'a\\0b', '€']) throws(() => h.set('x', bad), 'TypeError', `value ${JSON.stringify(bad)}`);
         throws(() => new Headers([['a']]), 'TypeError', 'short pair');
         throws(() => new Headers('a: b'), 'TypeError', 'string init');",
    );
}

// ---- Request / Response -----------------------------------------------------------------------------

#[test]
fn requests_normalise_their_method_and_url_and_keep_a_body_once() {
    holds(
        "const r = new Request(new URL('https://A.example/p?q'), { method: 'post', headers: { 'X-A': '1' }, body: 'hi' });
         eq([r.method, r.url, r.headers.get('x-a'), r.headers.get('content-type')],
            ['POST', 'https://a.example/p?q', '1', 'text/plain;charset=UTF-8'], 'parts');
         eq(new Request('https://a/', { method: 'patch' }).method, 'patch', 'only the standard methods are upper-cased');
         eq(new Request('https://a/').method, 'GET', 'GET by default');
         eq(new Request('https://a/').signal.aborted, false, 'a signal of its own');
         const copy = r.clone();
         eq(await r.text(), 'hi', 'text');
         eq(r.bodyUsed, true, 'used');
         eq(await r.text().catch((e) => e.name), 'TypeError', 'read twice');
         throws(() => r.clone(), 'TypeError', 'clone after reading');
         throws(() => new Request(r), 'TypeError', 'a used request as input');
         const again = new Request(copy, { headers: { b: '2' } });
         eq([again.method, again.url, [...again.headers]], ['POST', 'https://a.example/p?q', [['b', '2']]], 'from a request');
         eq(Array.from(new Uint8Array(await again.arrayBuffer())), [104, 105], 'its body');
         const empty = new Request('https://a/');
         eq([await empty.text(), await empty.text(), empty.bodyUsed], ['', '', false], 'no body is never used');
         const view = new Uint8Array([9, 1, 2, 9]).subarray(1, 3);
         eq(Array.from(new Uint8Array(await new Request('https://a/', { method: 'PUT', body: view }).arrayBuffer())), [1, 2], 'a view');
         eq(Array.from(new Uint8Array(await new Request('https://a/', { method: 'PUT', body: view.buffer }).arrayBuffer())), [9, 1, 2, 9], 'a buffer');
         throws(() => new Request('/relative'), 'TypeError', 'relative URL');
         throws(() => new Request('https://a/', { method: 'HEAD', body: 'x' }), 'TypeError', 'HEAD with a body');
         throws(() => new Request('https://a/', { method: '' }), 'TypeError', 'empty method');
         throws(() => new Request('https://a/', { signal: 'no' }), 'TypeError', 'not a signal');
         throws(() => new Request(), 'TypeError', 'no input');
         eq(Object.prototype.toString.call(r), '[object Request]', 'tag');",
    );
}

#[test]
fn responses_check_their_status_and_read_their_body() {
    holds(
        "const r = new Response('{\"a\":1}', { status: 201, statusText: 'Created', headers: { 'X-A': '1' } });
         eq([r.ok, r.status, r.statusText, r.url, r.redirected, r.headers.get('content-type')],
            [true, 201, 'Created', '', false, 'text/plain;charset=UTF-8'], 'parts');
         eq(await r.clone().json(), { a: 1 }, 'json');
         eq(await r.text(), '{\"a\":1}', 'text');
         throws(() => r.clone(), 'TypeError', 'clone after reading');
         const d = new Response();
         eq([d.status, d.ok, d.statusText, await d.text()], [200, true, '', ''], 'defaults');
         eq(new Response(null, { status: 404 }).ok, false, 'not ok');
         eq(new Response(null, { status: 204 }).status, 204, 'no body, null-body status');
         const j = Response.json({ b: [1] }, { status: 202 });
         eq([j.status, j.headers.get('content-type'), await j.json()], [202, 'application/json', { b: [1] }], 'Response.json');
         eq(Response.json(1, { headers: { 'content-type': 'text/x' } }).headers.get('content-type'), 'text/x', 'its own type');
         const form = new Response(new URLSearchParams('a=1'));
         eq([form.headers.get('content-type'), await form.text()], ['application/x-www-form-urlencoded;charset=UTF-8', 'a=1'], 'form');
         for (const status of [199, 600, 2.5, 'x']) throws(() => new Response(null, { status }), 'RangeError', `status ${status}`);
         throws(() => new Response('x', { status: 204 }), 'TypeError', 'a body with a null-body status');
         throws(() => Response.json(undefined), 'TypeError', 'not JSON');
         eq(Object.prototype.toString.call(r), '[object Response]', 'tag');",
    );
}

// ---- All of them ------------------------------------------------------------------------------------

#[test]
fn the_web_globals_tolerate_hostile_plugins() {
    // Plugins can replace built-ins the globals use; the sandbox itself must still not crash.
    let bundle = format!(
        "{HELPERS}
         Array.prototype.push = () => {{ throw new Error('push'); }};
         Map.prototype.get = () => {{ throw new Error('get'); }};
         Object.defineProperty(Object.prototype, 'then', {{ get() {{ throw new Error('then'); }} }});
         for (const f of [
           () => new URL('http://a/').searchParams.append('a', 'b'),
           () => new Headers({{ a: '1' }}).append('b', '2'),
           () => structuredClone(new Map([[1, 2]])),
           () => new TextDecoder().decode(new Uint8Array([1])),
           () => new AbortController().abort(),
           () => crypto.randomUUID(),
           () => new Request('https://a/', {{ method: 'POST', body: 'x', headers: {{ a: '1' }} }}).clone(),
           () => Response.json({{ a: 1 }}).clone(),
         ]) {{ try {{ f(); }} catch {{}} }}
         export default {{ ping() {{}} }};"
    );
    let (plugin, loaded) = load(&QuickJsEngine::new(), &bundle);
    assert_eq!(loaded, Ok(()));
    assert_eq!(call(&*plugin, "ping"), Ok(()));
}
