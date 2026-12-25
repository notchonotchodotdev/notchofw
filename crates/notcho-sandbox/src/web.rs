//! The web globals spec §11.6 lists beyond ES2023 and the timers (T-607). They are written in JS
//! (`web.js`); the parts JS can't do well (WHATWG URL parsing, UTF-8 decoding, randomness) are
//! Rust functions handed to it, never reachable from plugin code. It also puts `Date` on the
//! engine's wall clock (spec §8.2).

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use notcho_core::clock::Clock;
use rquickjs::function::{Func, Opt};
use rquickjs::{ArrayBuffer, Ctx, Exception, Object, TypedArray};
use url::{Url, form_urlencoded, quirks};

/// The JS half: a module whose default export installs the globals, given [`natives`].
pub const SOURCE: &str = include_str!("web.js");

/// The module's name, as it shows in stack traces.
pub const NAME: &str = "notcho:web";

/// The Rust functions `web.js` gets; `now` reads `clock`'s wall time, `monotonic` its monotonic
/// time since now in whole ms (which counts sleep and ignores clock changes, spec §8.2).
pub fn natives<'js>(ctx: &Ctx<'js>, clock: Arc<dyn Clock>) -> rquickjs::Result<Object<'js>> {
    let natives = Object::new(ctx.clone())?;
    let origin = clock.monotonic();
    let wall = clock.clone();
    natives.set("now", Func::from(move || epoch_ms(wall.wall())))?;
    let monotonic = move || whole_ms(clock.monotonic().saturating_sub(origin));
    natives.set("monotonic", Func::from(monotonic))?;
    natives.set("parseUrl", Func::from(parse_url))?;
    natives.set("setUrlPart", Func::from(set_url_part))?;
    natives.set("parseQuery", Func::from(parse_query))?;
    natives.set("serializeQuery", Func::from(serialize_query))?;
    natives.set("encodeUtf8", Func::from(encode_utf8))?;
    natives.set("decodeUtf8", Func::from(decode_utf8))?;
    natives.set("incompleteTail", Func::from(incomplete_tail))?;
    natives.set("randomBytes", Func::from(random_bytes))?;
    natives.set("encodeBase64", Func::from(encode_base64))?;
    natives.set("decodeBase64", Func::from(decode_base64))?;
    Ok(natives)
}

/// `elapsed` in whole ms, rounded down.
#[expect(
    clippy::cast_precision_loss,
    reason = "under 2^53 ms is 285,000 years of uptime, so exact"
)]
fn whole_ms(elapsed: Duration) -> f64 {
    elapsed.as_millis() as f64
}

/// `wall` as `Date` counts it: whole ms since 1970, rounded down.
#[expect(
    clippy::cast_precision_loss,
    reason = "a wall time within 285,000 years of 1970 is under 2^53 ms, so exact"
)]
fn epoch_ms(wall: SystemTime) -> f64 {
    match wall.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis() as f64,
        Err(before) => -(before.duration().as_nanos().div_ceil(1_000_000) as f64),
    }
}

/// A URL's parts, in the order `web.js` reads them.
fn parts(url: &Url) -> Vec<String> {
    vec![
        quirks::href(url).to_owned(),
        quirks::origin(url),
        quirks::protocol(url).to_owned(),
        quirks::username(url).to_owned(),
        quirks::password(url).to_owned(),
        quirks::host(url).to_owned(),
        quirks::hostname(url).to_owned(),
        quirks::port(url).to_owned(),
        quirks::pathname(url).to_owned(),
        quirks::search(url).to_owned(),
        quirks::hash(url).to_owned(),
    ]
}

/// Parses `input` against `base` as the WHATWG URL parser does; `None` if either fails.
fn parse_url(input: String, base: Opt<String>) -> Option<Vec<String>> {
    let base = match base.0 {
        Some(base) => Some(Url::parse(&base).ok()?),
        None => None,
    };
    let url = Url::options().base_url(base.as_ref()).parse(&input).ok()?;
    Some(parts(&url))
}

/// The parts of `href` after setting its `part` to `value`, as the URL's setters do: a value the
/// part can't take is ignored.
fn set_url_part(href: String, part: String, value: String) -> Option<Vec<String>> {
    let mut url = Url::parse(&href).ok()?;
    // Each setter reports whether it took the value; one that didn't leaves the URL as it was.
    _ = match part.as_str() {
        "protocol" => quirks::set_protocol(&mut url, &value),
        "username" => quirks::set_username(&mut url, &value),
        "password" => quirks::set_password(&mut url, &value),
        "host" => quirks::set_host(&mut url, &value),
        "hostname" => quirks::set_hostname(&mut url, &value),
        "port" => quirks::set_port(&mut url, &value),
        "pathname" => {
            quirks::set_pathname(&mut url, &value);
            Ok(())
        }
        "search" => {
            quirks::set_search(&mut url, &value);
            Ok(())
        }
        // The only other part `web.js` sets.
        _ => {
            quirks::set_hash(&mut url, &value);
            Ok(())
        }
    };
    Some(parts(&url))
}

/// Name-value pairs from `application/x-www-form-urlencoded` text, flattened.
fn parse_query(query: String) -> Vec<String> {
    form_urlencoded::parse(query.as_bytes())
        .flat_map(|(name, value)| [name.into_owned(), value.into_owned()])
        .collect()
}

/// Flattened name-value pairs as `application/x-www-form-urlencoded` text.
fn serialize_query(pairs: Vec<String>) -> String {
    let mut serializer = form_urlencoded::Serializer::new(String::new());
    for [name, value] in pairs.as_chunks::<2>().0 {
        serializer.append_pair(name, value);
    }
    serializer.finish()
}

/// `text` as UTF-8. `web.js` replaces lone surrogates first, so it converts to a Rust string.
fn encode_utf8<'js>(ctx: Ctx<'js>, text: String) -> rquickjs::Result<ArrayBuffer<'js>> {
    ArrayBuffer::new(ctx, text.into_bytes())
}

/// Decodes `bytes` as UTF-8, replacing what isn't with U+FFFD, or throwing a `TypeError` if
/// `fatal`.
fn decode_utf8<'js>(
    ctx: Ctx<'js>,
    bytes: TypedArray<'js, u8>,
    fatal: bool,
) -> rquickjs::Result<String> {
    let bytes = read(&bytes);
    if fatal {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| Exception::throw_type(&ctx, "The encoded data was not valid UTF-8"))?;
        return Ok(text.to_owned());
    }
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

/// How many bytes at the end of `bytes` start a character that isn't complete yet.
fn incomplete_tail(bytes: TypedArray<'_, u8>) -> usize {
    let Some(last) = read(&bytes).utf8_chunks().last() else {
        return 0;
    };
    let invalid = last.invalid();
    match std::str::from_utf8(invalid) {
        Err(error) if error.error_len().is_none() => invalid.len(),
        _ => 0,
    }
}

/// The bytes a `Uint8Array` views; none if its buffer is detached.
fn read<'a>(bytes: &'a TypedArray<'_, u8>) -> &'a [u8] {
    // SAFETY: callers only read the slice, and no JS runs while they hold it, so nothing can
    // detach or resize the buffer under them.
    unsafe { bytes.as_bytes() }.unwrap_or_default()
}

/// `length` bytes from the OS's secure random source, or `None` if it has none to give.
fn random_bytes<'js>(ctx: Ctx<'js>, length: usize) -> rquickjs::Result<Option<ArrayBuffer<'js>>> {
    let mut bytes = vec![0; length];
    let filled = getrandom::fill(&mut bytes).is_ok();
    filled.then(|| ArrayBuffer::new(ctx, bytes)).transpose()
}

/// `bytes` as base64, as `fetch` sends a body over the bridge.
fn encode_base64(bytes: TypedArray<'_, u8>) -> String {
    STANDARD.encode(read(&bytes))
}

/// The bytes base64 `text` stands for, as a reply's body arrives; a `TypeError` if it isn't base64.
fn decode_base64<'js>(ctx: Ctx<'js>, text: String) -> rquickjs::Result<ArrayBuffer<'js>> {
    let bytes = STANDARD
        .decode(text)
        .map_err(|_| Exception::throw_type(&ctx, "The response body is not base64"))?;
    ArrayBuffer::new(ctx, bytes)
}
