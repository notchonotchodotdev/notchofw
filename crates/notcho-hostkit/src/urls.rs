//! The URLs the URL opener opens (spec §13.1): `NotchoHostKit`'s `OpenableURL`.

/// `url` if the opener may open it: `https:` with a host, or `mailto:`, the scheme in any case.
/// The core checked and serialized each one already; the host checks the scheme again, as
/// defence in depth, since a shell opener also runs a path or any registered scheme it is handed.
/// A serialized URL is percent-encoded, so whitespace or a control character means it isn't one.
pub fn openable_url(url: &str) -> Option<&str> {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = url.split_once(':')?;
    if scheme.eq_ignore_ascii_case("mailto") {
        return Some(url);
    }
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.strip_prefix("//")?.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    // An IPv6 host is bracketed, its colons not a port's.
    let host = match host.split_once(']') {
        Some((bracketed, _)) => bracketed,
        None => host.split(':').next()?,
    };
    (!host.is_empty()).then_some(url)
}
