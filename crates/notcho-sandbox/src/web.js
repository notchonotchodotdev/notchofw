// The web globals of spec §11.6 beyond ES2023 and the timers (T-607). The sandbox runs this module
// before the plugin's bundle and calls its default export with Rust natives (web.rs) that the
// plugin never sees.

export default (natives) => {
  /** An Error named like the DOMException the web would throw; spec §11.6 has no DOMException. */
  const namedError = (name, message) => {
    const error = new Error(message);
    Object.defineProperty(error, "name", { value: name, writable: true, configurable: true });
    return error;
  };

  /** Throws the TypeError WebIDL throws when a required argument is missing. */
  const required = (args, count, what) => {
    if (args.length < count) throw new TypeError(`${what} needs ${count} argument${count > 1 ? "s" : ""}`);
  };

  /** A string with lone surrogates replaced by U+FFFD, as WebIDL's USVString does. */
  const usv = (value) => String(value).toWellFormed();

  /** Name-value pairs from an init that is a sequence of pairs or a record. */
  const pairsFrom = (init, what) => {
    if (typeof init !== "object" || init === null) throw new TypeError(`${what} needs pairs or a record`);
    if (typeof init[Symbol.iterator] === "function") {
      return Array.from(init, (pair) => {
        const items = Array.from(pair);
        if (items.length !== 2) throw new TypeError(`${what}: each pair needs exactly a name and a value`);
        return items;
      });
    }
    return Object.keys(init).map((key) => [key, init[key]]);
  };

  /** `list` without its pairs named `name` after the first, which becomes `pair`; or with `pair` added. */
  const replaceFirst = (list, name, pair) => {
    const first = list.findIndex(([n]) => n === name);
    if (first < 0) return [...list, pair];
    return list.filter(([n], i) => i <= first || n !== name).map((p, i) => (i === first ? pair : p));
  };

  // ---- URLSearchParams ----------------------------------------------------------------------------

  /** A URL's search params tell their URL when they change. */
  const onChange = new WeakMap();
  let reparse;

  class URLSearchParams {
    #pairs = [];

    static {
      reparse = (params, query) => params.#parse(query);
    }

    constructor(init = "") {
      if (init instanceof URLSearchParams) this.#pairs = [...init];
      else if (typeof init === "object" && init !== null)
        this.#pairs = pairsFrom(init, "URLSearchParams").map(([n, v]) => [usv(n), usv(v)]);
      else this.#parse(usv(init).replace(/^\?/, ""));
    }

    #parse(query) {
      const flat = natives.parseQuery(query);
      this.#pairs = [];
      for (let i = 0; i < flat.length; i += 2) this.#pairs.push([flat[i], flat[i + 1]]);
    }

    #changed() {
      onChange.get(this)?.(this.toString());
    }

    get size() {
      return this.#pairs.length;
    }
    append(...args) {
      required(args, 2, "append");
      const [name, value] = args;
      this.#pairs.push([usv(name), usv(value)]);
      this.#changed();
    }
    delete(...args) {
      required(args, 1, "delete");
      const [name, value] = args;
      const [n, v] = [usv(name), value === undefined ? undefined : usv(value)];
      this.#pairs = this.#pairs.filter(([pn, pv]) => pn !== n || (v !== undefined && pv !== v));
      this.#changed();
    }
    get(...args) {
      required(args, 1, "get");
      const [name] = args;
      const n = usv(name);
      return this.#pairs.find(([pn]) => pn === n)?.[1] ?? null;
    }
    getAll(...args) {
      required(args, 1, "getAll");
      const [name] = args;
      const n = usv(name);
      return this.#pairs.filter(([pn]) => pn === n).map(([, pv]) => pv);
    }
    has(...args) {
      required(args, 1, "has");
      const [name, value] = args;
      const [n, v] = [usv(name), value === undefined ? undefined : usv(value)];
      return this.#pairs.some(([pn, pv]) => pn === n && (v === undefined || pv === v));
    }
    set(...args) {
      required(args, 2, "set");
      const [name, value] = args;
      const n = usv(name);
      this.#pairs = replaceFirst(this.#pairs, n, [n, usv(value)]);
      this.#changed();
    }
    sort() {
      // Array sort is stable, and `<` compares UTF-16 code units, as the standard asks.
      this.#pairs.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
      this.#changed();
    }
    forEach(callback, thisArg) {
      for (const [name, value] of this) callback.call(thisArg, value, name, this);
    }
    *entries() {
      for (const [name, value] of this.#pairs) yield [name, value];
    }
    *keys() {
      for (const [name] of this.#pairs) yield name;
    }
    *values() {
      for (const [, value] of this.#pairs) yield value;
    }
    [Symbol.iterator]() {
      return this.entries();
    }
    toString() {
      return natives.serializeQuery(this.#pairs.flat());
    }
  }

  // ---- URL ----------------------------------------------------------------------------------------

  const PARTS = ["href", "origin", "protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash"];
  const named = (parts) => (parts ? Object.fromEntries(PARTS.map((name, i) => [name, parts[i]])) : null);
  const parse = (url, base) => named(base === undefined ? natives.parseUrl(usv(url)) : natives.parseUrl(usv(url), usv(base)));

  class URL {
    #parts;
    #params;

    constructor(...args) {
      required(args, 1, "URL");
      const [url, base] = args;
      this.#parts = parse(url, base);
      if (!this.#parts) throw new TypeError(`Invalid URL: ${usv(url)}`);
      this.#params = new URLSearchParams(this.#parts.search);
      onChange.set(this.#params, (query) => {
        this.#parts = named(natives.setUrlPart(this.#parts.href, "search", query));
      });
    }

    static canParse(...args) {
      required(args, 1, "canParse");
      const [url, base] = args;
      return parse(url, base) !== null;
    }
    static parse(...args) {
      required(args, 1, "parse");
      const [url, base] = args;
      return parse(url, base) && new URL(url, base);
    }

    #set(part, value) {
      this.#parts = named(natives.setUrlPart(this.#parts.href, part, usv(value)));
      reparse(this.#params, this.#parts.search.slice(1));
    }

    get href() {
      return this.#parts.href;
    }
    set href(value) {
      const parts = parse(value);
      if (!parts) throw new TypeError(`Invalid URL: ${usv(value)}`);
      this.#parts = parts;
      reparse(this.#params, parts.search.slice(1));
    }
    get origin() {
      return this.#parts.origin;
    }
    get protocol() {
      return this.#parts.protocol;
    }
    set protocol(value) {
      this.#set("protocol", value);
    }
    get username() {
      return this.#parts.username;
    }
    set username(value) {
      this.#set("username", value);
    }
    get password() {
      return this.#parts.password;
    }
    set password(value) {
      this.#set("password", value);
    }
    get host() {
      return this.#parts.host;
    }
    set host(value) {
      this.#set("host", value);
    }
    get hostname() {
      return this.#parts.hostname;
    }
    set hostname(value) {
      this.#set("hostname", value);
    }
    get port() {
      return this.#parts.port;
    }
    set port(value) {
      this.#set("port", value);
    }
    get pathname() {
      return this.#parts.pathname;
    }
    set pathname(value) {
      this.#set("pathname", value);
    }
    get search() {
      return this.#parts.search;
    }
    set search(value) {
      this.#set("search", value);
    }
    get searchParams() {
      return this.#params;
    }
    get hash() {
      return this.#parts.hash;
    }
    set hash(value) {
      this.#set("hash", value);
    }
    toString() {
      return this.#parts.href;
    }
    toJSON() {
      return this.#parts.href;
    }
  }

  // ---- TextEncoder / TextDecoder ------------------------------------------------------------------

  /** How many bytes UTF-8 uses for the code point `cp`. */
  const utf8Length = (cp) => (cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4);

  class TextEncoder {
    get encoding() {
      return "utf-8";
    }
    encode(input = "") {
      return new Uint8Array(natives.encodeUtf8(usv(input)));
    }
    encodeInto(...args) {
      required(args, 2, "encodeInto");
      const [source, destination] = args;
      if (!(destination instanceof Uint8Array)) throw new TypeError("encodeInto needs a Uint8Array");
      const text = usv(source);
      let read = 0;
      let written = 0;
      for (const char of text) {
        const length = utf8Length(char.codePointAt(0));
        if (written + length > destination.length) break;
        read += char.length;
        written += length;
      }
      destination.set(this.encode(text.slice(0, read)));
      return { read, written };
    }
  }

  const UTF8_LABELS = ["unicode-1-1-utf-8", "unicode11utf8", "unicode20utf8", "utf-8", "utf8", "x-unicode20utf8"];

  /** The bytes of a BufferSource, as a Uint8Array over the same memory. */
  const byteView = (input) => {
    if (input instanceof ArrayBuffer || input instanceof SharedArrayBuffer) return new Uint8Array(input);
    if (ArrayBuffer.isView(input)) return new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
    throw new TypeError("decode needs an ArrayBuffer or a view of one");
  };

  class TextDecoder {
    #fatal;
    #ignoreBOM;
    #pending = new Uint8Array(0);
    #started = false;

    constructor(label = "utf-8", options = {}) {
      if (!UTF8_LABELS.includes(String(label).trim().toLowerCase())) throw new RangeError(`The encoding ${label} is not supported`);
      this.#fatal = Boolean(options?.fatal);
      this.#ignoreBOM = Boolean(options?.ignoreBOM);
    }
    get encoding() {
      return "utf-8";
    }
    get fatal() {
      return this.#fatal;
    }
    get ignoreBOM() {
      return this.#ignoreBOM;
    }
    decode(input, options = {}) {
      const fresh = input === undefined ? new Uint8Array(0) : byteView(input);
      const bytes = new Uint8Array(this.#pending.length + fresh.length);
      bytes.set(this.#pending);
      bytes.set(fresh, this.#pending.length);
      const stream = Boolean(options?.stream);
      const used = bytes.length - (stream ? natives.incompleteTail(bytes) : 0);
      let text = natives.decodeUtf8(bytes.subarray(0, used), this.#fatal);
      this.#pending = bytes.slice(used);
      if (!this.#started && text.length > 0) {
        this.#started = true;
        if (!this.#ignoreBOM && text.startsWith("\uFEFF")) text = text.slice(1);
      }
      if (!stream) this.#started = false;
      return text;
    }
  }

  // ---- atob / btoa --------------------------------------------------------------------------------

  const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

  function btoa(...args) {
    required(args, 1, "btoa");
    const [data] = args;
    const text = String(data);
    if (/[^\0-\xFF]/.test(text)) throw namedError("InvalidCharacterError", "btoa takes only characters up to U+00FF");
    let out = "";
    for (let i = 0; i < text.length; i += 3) {
      const bits = (text.charCodeAt(i) << 16) | ((text.charCodeAt(i + 1) || 0) << 8) | (text.charCodeAt(i + 2) || 0);
      out += BASE64[bits >> 18] + BASE64[(bits >> 12) & 63];
      out += i + 1 < text.length ? BASE64[(bits >> 6) & 63] : "=";
      out += i + 2 < text.length ? BASE64[bits & 63] : "=";
    }
    return out;
  }

  /** Forgiving-base64 decode (WHATWG Infra). */
  function atob(...args) {
    required(args, 1, "atob");
    const [data] = args;
    let text = String(data).replace(/[\t\n\f\r ]/g, "");
    if (text.length % 4 === 0) text = text.replace(/==?$/, "");
    if (text.length % 4 === 1 || /[^A-Za-z0-9+/]/.test(text))
      throw namedError("InvalidCharacterError", "atob was given text that isn't base64");
    let out = "";
    let bits = 0;
    let count = 0;
    for (const char of text) {
      bits = ((bits << 6) | BASE64.indexOf(char)) & 0xffffff;
      count += 6;
      if (count >= 8) {
        count -= 8;
        out += String.fromCharCode((bits >> count) & 0xff);
      }
    }
    return out;
  }

  // ---- structuredClone ----------------------------------------------------------------------------

  const ERRORS = [EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError];
  const UNCLONEABLE = [WeakMap, WeakSet, WeakRef, Promise, FinalizationRegistry, Symbol];

  function structuredClone(...args) {
    required(args, 1, "structuredClone");
    const [value, options] = args;
    if (options?.transfer?.length) throw namedError("DataCloneError", "Transferring objects isn't supported");
    const copies = new Map();
    const copy = (v) => {
      if (typeof v === "function" || typeof v === "symbol" || UNCLONEABLE.some((T) => v instanceof T))
        throw namedError("DataCloneError", `${Object.prototype.toString.call(v)} could not be cloned`);
      if (typeof v !== "object" || v === null) return v;
      if (copies.has(v)) return copies.get(v);
      const keep = (c) => {
        copies.set(v, c);
        return c;
      };
      if (v instanceof Boolean || v instanceof Number || v instanceof String || v instanceof BigInt) return keep(Object(v.valueOf()));
      if (v instanceof Date) return keep(new Date(v.getTime()));
      if (v instanceof RegExp) return keep(new RegExp(v.source, v.flags));
      if (v instanceof ArrayBuffer || v instanceof SharedArrayBuffer) return keep(v.slice(0));
      if (ArrayBuffer.isView(v)) {
        const length = v instanceof DataView ? v.byteLength : v.length;
        return keep(new v.constructor(copy(v.buffer), v.byteOffset, length));
      }
      if (v instanceof Map) {
        const m = keep(new Map());
        for (const [key, item] of v) m.set(copy(key), copy(item));
        return m;
      }
      if (v instanceof Set) {
        const s = keep(new Set());
        for (const item of v) s.add(copy(item));
        return s;
      }
      if (v instanceof Error) {
        const Type = ERRORS.find((T) => v instanceof T) ?? Error;
        return keep(new Type(v.message));
      }
      const out = keep(Array.isArray(v) ? new Array(v.length) : {});
      for (const key of Object.keys(v)) out[key] = copy(v[key]);
      return out;
    };
    return copy(value);
  }

  // ---- crypto -------------------------------------------------------------------------------------

  const MAX_RANDOM_BYTES = 65536;

  const crypto = {
    getRandomValues(...args) {
      required(args, 1, "getRandomValues");
      const [array] = args;
      if (!ArrayBuffer.isView(array)) throw new TypeError("getRandomValues needs an integer typed array");
      if (array instanceof DataView || array instanceof Float32Array || array instanceof Float64Array)
        throw namedError("TypeMismatchError", "getRandomValues needs an integer typed array");
      if (array.byteLength > MAX_RANDOM_BYTES)
        throw namedError("QuotaExceededError", `getRandomValues fills at most ${MAX_RANDOM_BYTES} bytes`);
      const random = natives.randomBytes(array.byteLength);
      if (random == null) throw new Error("The system has no secure random source");
      new Uint8Array(array.buffer, array.byteOffset, array.byteLength).set(new Uint8Array(random));
      return array;
    },
    randomUUID() {
      const b = crypto.getRandomValues(new Uint8Array(16));
      b[6] = (b[6] & 0x0f) | 0x40; // version 4
      b[8] = (b[8] & 0x3f) | 0x80; // RFC 9562 variant
      const hex = Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
      return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
    },
  };

  // ---- AbortController / AbortSignal --------------------------------------------------------------

  const CREATE = Symbol("create");
  let abort;

  class AbortSignal {
    #aborted = false;
    #reason;
    #listeners = [];
    onabort = null;

    static {
      abort = (signal, reason) => signal.#abort(reason);
    }

    constructor(key) {
      if (key !== CREATE) throw new TypeError("Illegal constructor");
    }

    static abort(reason) {
      const signal = new AbortSignal(CREATE);
      signal.#abort(reason);
      return signal;
    }
    static timeout(...args) {
      required(args, 1, "timeout");
      const [ms] = args;
      const signal = new AbortSignal(CREATE);
      setTimeout(() => signal.#abort(namedError("TimeoutError", "The operation timed out")), ms);
      return signal;
    }
    static any(signals) {
      const all = Array.from(signals);
      if (!all.every((s) => s instanceof AbortSignal)) throw new TypeError("AbortSignal.any needs AbortSignals");
      const signal = new AbortSignal(CREATE);
      const done = all.find((s) => s.aborted);
      if (done) signal.#abort(done.reason);
      else for (const s of all) s.addEventListener("abort", () => signal.#abort(s.reason));
      return signal;
    }

    get aborted() {
      return this.#aborted;
    }
    get reason() {
      return this.#reason;
    }
    throwIfAborted() {
      if (this.#aborted) throw this.#reason;
    }
    addEventListener(type, listener) {
      if (listener === null || listener === undefined || this.#aborted) return;
      if (!this.#listeners.some((l) => l.type === type && l.listener === listener)) this.#listeners.push({ type, listener });
    }
    removeEventListener(type, listener) {
      this.#listeners = this.#listeners.filter((l) => l.type !== type || l.listener !== listener);
    }

    #abort(reason) {
      if (this.#aborted) return;
      this.#aborted = true;
      this.#reason = reason === undefined ? namedError("AbortError", "This operation was aborted") : reason;
      const event = { type: "abort", target: this, currentTarget: this };
      const listeners = this.#listeners.filter((l) => l.type === "abort").map((l) => l.listener);
      this.#listeners = [];
      for (const listener of [this.onabort, ...listeners]) {
        try {
          if (typeof listener === "function") listener.call(this, event);
          else listener?.handleEvent?.(event);
        } catch (error) {
          // A listener's exception doesn't stop the others; it fails the job, as an uncaught one does.
          queueMicrotask(() => {
            throw error;
          });
        }
      }
    }
  }

  class AbortController {
    #signal = new AbortSignal(CREATE);
    get signal() {
      return this.#signal;
    }
    abort(reason) {
      abort(this.#signal, reason);
    }
  }

  // ---- Headers ------------------------------------------------------------------------------------

  const TOKEN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;

  const headerName = (name) => {
    const text = String(name);
    if (!TOKEN.test(text)) throw new TypeError(`Invalid header name: ${JSON.stringify(text)}`);
    return text.toLowerCase();
  };

  const headerValue = (value) => {
    const text = String(value).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, "");
    if (/[\0\r\n]|[^\0-\xFF]/.test(text)) throw new TypeError(`Invalid header value: ${JSON.stringify(text)}`);
    return text;
  };

  class Headers {
    #list = [];

    constructor(init) {
      if (init === undefined) return;
      const pairs = init instanceof Headers ? [...init] : pairsFrom(init, "Headers");
      for (const [name, value] of pairs) this.append(name, value);
    }
    append(...args) {
      required(args, 2, "append");
      const [name, value] = args;
      this.#list.push([headerName(name), headerValue(value)]);
    }
    delete(name) {
      const n = headerName(name);
      this.#list = this.#list.filter(([ln]) => ln !== n);
    }
    get(name) {
      const n = headerName(name);
      const values = this.#list.filter(([ln]) => ln === n).map(([, v]) => v);
      return values.length ? values.join(", ") : null;
    }
    getSetCookie() {
      return this.#list.filter(([ln]) => ln === "set-cookie").map(([, v]) => v);
    }
    has(name) {
      const n = headerName(name);
      return this.#list.some(([ln]) => ln === n);
    }
    set(...args) {
      required(args, 2, "set");
      const [name, value] = args;
      const n = headerName(name);
      this.#list = replaceFirst(this.#list, n, [n, headerValue(value)]);
    }
    forEach(callback, thisArg) {
      for (const [name, value] of this) callback.call(thisArg, value, name, this);
    }
    *entries() {
      for (const name of [...new Set(this.#list.map(([n]) => n))].sort()) {
        if (name === "set-cookie") for (const value of this.getSetCookie()) yield [name, value];
        else yield [name, this.get(name)];
      }
    }
    *keys() {
      for (const [name] of this.entries()) yield name;
    }
    *values() {
      for (const [, value] of this.entries()) yield value;
    }
    [Symbol.iterator]() {
      return this.entries();
    }
  }

  // ---- Request / Response / fetch ----------------------------------------------------------------

  const encoder = new TextEncoder();

  /** A body's bytes and the content type it implies, as the Fetch standard extracts them. */
  const extractBody = (body) => {
    if (body instanceof ArrayBuffer) return [new Uint8Array(body.slice(0)), null];
    if (ArrayBuffer.isView(body)) {
      return [new Uint8Array(body.buffer.slice(body.byteOffset, body.byteOffset + body.byteLength)), null];
    }
    if (body instanceof URLSearchParams) {
      return [encoder.encode(body.toString()), "application/x-www-form-urlencoded;charset=UTF-8"];
    }
    return [encoder.encode(usv(body)), "text/plain;charset=UTF-8"];
  };

  /** `init.body`'s bytes, with its implied content type added to `headers` unless one is set. */
  const bodyBytes = (body, headers) => {
    if (body === undefined || body === null) return null;
    const [bytes, type] = extractBody(body);
    if (type && !headers.has("content-type")) headers.set("content-type", type);
    return bytes;
  };

  let bytesOf;

  /** What Request and Response share: a body, fully buffered, read once. */
  class Body {
    #bytes;
    #used = false;

    static {
      bytesOf = (body) => body.#bytes;
    }

    constructor(bytes) {
      this.#bytes = bytes;
    }
    get bodyUsed() {
      return this.#used;
    }
    #consume() {
      if (this.#used) throw new TypeError("The body has already been read");
      if (this.#bytes === null) return new Uint8Array(0);
      this.#used = true;
      return this.#bytes;
    }
    async arrayBuffer() {
      return this.#consume().slice().buffer;
    }
    async text() {
      return new TextDecoder().decode(this.#consume());
    }
    async json() {
      return JSON.parse(await this.text());
    }
  }

  const METHODS = ["DELETE", "GET", "HEAD", "OPTIONS", "POST", "PUT"];

  class Request extends Body {
    #method;
    #url;
    #headers;
    #signal;

    constructor(...args) {
      required(args, 1, "Request");
      const [input, init = {}] = args;
      const from = input instanceof Request ? input : null;
      if (from?.bodyUsed) throw new TypeError("The request's body has already been read");
      const url = from ? from.url : new URL(usv(input)).href;
      let method = init.method === undefined ? (from?.method ?? "GET") : String(init.method);
      if (!TOKEN.test(method)) throw new TypeError(`Invalid method: ${JSON.stringify(method)}`);
      if (METHODS.includes(method.toUpperCase())) method = method.toUpperCase();
      const signal = init.signal ?? from?.signal ?? new AbortController().signal;
      if (!(signal instanceof AbortSignal)) throw new TypeError("signal must be an AbortSignal");
      const headers = new Headers(init.headers ?? from?.headers);
      let bytes = from ? bytesOf(from) : null;
      if (init.body !== undefined && init.body !== null) {
        if (method === "GET" || method === "HEAD") throw new TypeError(`A ${method} request can't have a body`);
        bytes = bodyBytes(init.body, headers);
      }
      super(bytes);
      this.#method = method;
      this.#url = url;
      this.#headers = headers;
      this.#signal = signal;
    }
    get method() {
      return this.#method;
    }
    get url() {
      return this.#url;
    }
    get headers() {
      return this.#headers;
    }
    get signal() {
      return this.#signal;
    }
    clone() {
      if (this.bodyUsed) throw new TypeError("The request's body has already been read");
      return new Request(this);
    }
  }

  /** Statuses whose responses have no body. */
  const NULL_BODY = [101, 103, 204, 205, 304];

  class Response extends Body {
    #status;
    #statusText;
    #headers;
    #url;
    #redirected;

    /** `raw` (internal) takes `init` as the response's parts, unchecked, as the network gave them. */
    constructor(body = null, init = {}, raw = undefined) {
      const parts = raw === CREATE ? init : checkedResponse(body, init);
      super(parts.bytes);
      this.#status = parts.status;
      this.#statusText = parts.statusText;
      this.#headers = parts.headers;
      this.#url = parts.url ?? "";
      this.#redirected = parts.redirected ?? false;
    }
    static json(data, init = {}) {
      const text = JSON.stringify(data);
      if (text === undefined) throw new TypeError("Response.json needs JSON-serialisable data");
      const headers = new Headers(init.headers);
      if (!headers.has("content-type")) headers.set("content-type", "application/json");
      return new Response(text, { ...init, headers });
    }
    get ok() {
      return this.#status >= 200 && this.#status <= 299;
    }
    get status() {
      return this.#status;
    }
    get statusText() {
      return this.#statusText;
    }
    get headers() {
      return this.#headers;
    }
    get url() {
      return this.#url;
    }
    get redirected() {
      return this.#redirected;
    }
    clone() {
      if (this.bodyUsed) throw new TypeError("The response's body has already been read");
      const parts = {
        bytes: bytesOf(this),
        status: this.#status,
        statusText: this.#statusText,
        headers: new Headers(this.#headers),
        url: this.#url,
        redirected: this.#redirected,
      };
      return new Response(null, parts, CREATE);
    }
  }

  /** A Response's parts from its constructor's arguments, checked as the Fetch standard does. */
  const checkedResponse = (body, init) => {
    const status = init.status === undefined ? 200 : Number(init.status);
    if (!Number.isInteger(status) || status < 200 || status > 599) {
      throw new RangeError(`A response's status must be 200 to 599, not ${init.status}`);
    }
    const statusText = init.statusText === undefined ? "" : String(init.statusText);
    const headers = new Headers(init.headers);
    if (body !== null && body !== undefined && NULL_BODY.includes(status)) {
      throw new TypeError(`A ${status} response can't have a body`);
    }
    return { bytes: bodyBytes(body, headers), status, statusText, headers };
  };

  /** The Response for the core's `fetch` reply (`FetchReply`). */
  const fromReply = ({ url, redirected, status, headers, body }) => {
    const bytes = new Uint8Array(natives.decodeBase64(body));
    const parts = { bytes, status, statusText: "", headers: new Headers(headers), url, redirected };
    return new Response(null, parts, CREATE);
  };

  /**
   * Sends the request as a `fetch` host call. Aborting rejects with the signal's reason at once and
   * tells the core to stop the exchange, which then settles nothing (spec §13.3).
   */
  const fetch = (...args) =>
    new Promise((resolve, reject) => {
      const request = new Request(...args);
      const { signal } = request;
      signal.throwIfAborted();
      const [id, reply] = natives.call("fetch", {
        method: request.method,
        url: request.url,
        headers: [...request.headers],
        body: natives.encodeBase64(bytesOf(request) ?? new Uint8Array(0)),
      });
      const onAbort = () => {
        natives.forget(id);
        natives.call("fetch.abort", id)[1].catch(() => {});
        reject(signal.reason);
      };
      signal.addEventListener("abort", onAbort);
      const settled = () => signal.removeEventListener("abort", onAbort);
      reply.then(fromReply).then(
        (response) => {
          settled();
          resolve(response);
        },
        (error) => {
          settled();
          reject(error);
        },
      );
    });

  // ---- console ----------------------------------------------------------------------------------

  /** Nesting deeper than this shows as `[Object]` or `[Array]`. */
  const MAX_DEPTH = 4;

  /** An error as the console shows it at the top of a line: its text, then its stack if readable. */
  const showError = (error) => {
    let stack;
    try {
      stack = error.stack;
    } catch {
      // The plugin's own `stack` getter threw; show the error without it.
    }
    return typeof stack === "string" && stack.trim() !== "" ? `${error}\n${stack.trimEnd()}` : String(error);
  };

  /** `value` as the console shows it, inside `ancestors`: strings are quoted only inside objects. */
  const show = (value, ancestors) => {
    if (typeof value === "string") return ancestors.length === 0 ? value : JSON.stringify(value);
    if (typeof value === "bigint") return `${value}n`;
    if (typeof value === "symbol") return value.toString();
    if (typeof value === "function") return `[Function ${value.name || "(anonymous)"}]`;
    if (typeof value !== "object" || value === null) return String(value);
    // A nested error shows as text only: its stack would break up the line around it.
    if (value instanceof Error) return ancestors.length === 0 ? showError(value) : String(value);
    if (value instanceof Date) return Number.isNaN(value.getTime()) ? "Invalid Date" : value.toISOString();
    if (ancestors.includes(value)) return "[Circular]";
    const kind = value instanceof Map ? "Map" : value instanceof Set ? "Set" : Array.isArray(value) ? "Array" : "Object";
    if (ancestors.length === MAX_DEPTH) return `[${kind}]`;
    const inner = [...ancestors, value];
    const shown = (item) => show(item, inner);
    if (kind === "Map") {
      const entries = [...value].map(([key, item]) => `${shown(key)} => ${shown(item)}`);
      return `Map(${value.size}) {${entries.join(", ")}}`;
    }
    if (kind === "Set") return `Set(${value.size}) {${[...value].map(shown).join(", ")}}`;
    if (kind === "Array") return `[${value.map(shown).join(", ")}]`;
    return `{${Object.keys(value)
      .map((key) => `${key}: ${shown(value[key])}`)
      .join(", ")}}`;
  };

  /** One console line: the arguments shown and joined with spaces. */
  const line = (args) =>
    args
      .map((arg) => {
        try {
          return show(arg, []);
        } catch {
          return "[unprintable]";
        }
      })
      .join(" ");

  const console = {
    debug: (...args) => natives.debug(line(args)),
    log: (...args) => natives.info(line(args)),
    info: (...args) => natives.info(line(args)),
    warn: (...args) => natives.warn(line(args)),
    error: (...args) => natives.error(line(args)),
  };

  // ---- Date -------------------------------------------------------------------------------------

  /** `Date` reading "now" from the engine's wall clock (spec §8.2); a date from a value is as built in. */
  const SystemDate = globalThis.Date;
  const now = () => natives.now();
  const WallDate = function (...args) {
    if (new.target === undefined) return new SystemDate(now()).toString();
    return Reflect.construct(SystemDate, args.length === 0 ? [now()] : args, new.target);
  };
  const method = (value) => ({ value, writable: true, configurable: true });
  Object.defineProperties(WallDate, {
    name: { value: "Date" },
    prototype: { value: SystemDate.prototype, writable: false },
    length: { value: SystemDate.length },
    now: method(now),
    parse: method(SystemDate.parse),
    UTC: method(SystemDate.UTC),
  });
  Object.defineProperty(SystemDate.prototype, "constructor", method(WallDate));
  Object.defineProperty(globalThis, "Date", method(WallDate));

  // ---- performance -------------------------------------------------------------------------------

  /** `performance.now()`: whole ms of monotonic time since the plugin started, counting sleep; a wall-clock change
   * doesn't move it (spec §8.2). */
  const performance = Object.defineProperty({ now: () => natives.monotonic() }, Symbol.toStringTag, { value: "Performance" });

  // ---- Install ------------------------------------------------------------------------------------

  const globals = {
    URL,
    URLSearchParams,
    TextEncoder,
    TextDecoder,
    atob,
    btoa,
    structuredClone,
    crypto,
    AbortController,
    AbortSignal,
    Headers,
    Request,
    Response,
    fetch,
    console,
    performance,
  };
  for (const [name, value] of Object.entries(globals)) {
    if (typeof value === "function" && value.prototype) {
      Object.defineProperty(value.prototype, Symbol.toStringTag, { value: name, configurable: true });
    }
    Object.defineProperty(globalThis, name, { value, writable: true, configurable: true });
  }
};
