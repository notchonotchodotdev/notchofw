//! Reading what clients send: emails, domains, names, websites and scopes.

use super::*;

/// `email` trimmed and lowercased, if it reads as one address: one `@`, a dotted domain, no
/// spaces or control characters, at most 254 bytes.
pub(super) fn normalize_email(email: &str) -> Option<String> {
    let email = email.trim().to_lowercase();
    let (local, domain) = email.split_once('@')?;
    let readable = email.len() <= 254
        && !local.is_empty()
        && !domain.contains('@')
        && normalize_domain(domain).is_some()
        && !email.chars().any(|c| c.is_whitespace() || c.is_control());
    readable.then_some(email)
}

/// `domain` trimmed and lowercased, if it is a host name of two labels or more.
pub(super) fn normalize_domain(domain: &str) -> Option<String> {
    let domain = domain.trim().to_lowercase();
    let labels: Vec<&str> = domain.split('.').collect();
    let readable = domain.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    readable.then_some(domain)
}

/// A display name, trimmed; empty clears it.
pub(super) fn display_name(name: &str) -> Result<Option<String>> {
    let name = name.trim();
    if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(Error::InvalidInput(
            "display_name",
            "use at most 64 characters on one line",
        ));
    }
    Ok((!name.is_empty()).then(|| name.to_owned()))
}

/// A website, trimmed; empty clears it. Only `https://` URLs with a host.
pub(super) fn website(text: &str) -> Result<Option<String>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let readable = text.len() <= MAX_URL_BYTES
        && url::Url::parse(text).is_ok_and(|url| {
            url.scheme() == "https" && url.host_str().is_some_and(|h| !h.is_empty())
        });
    if readable {
        Ok(Some(text.to_owned()))
    } else {
        Err(Error::InvalidInput("website", "use an https:// address"))
    }
}

/// Publish scopes, sorted and without repeats: `publish:*` or `publish:<plugin id>`; none if any
/// doesn't read or there are none.
pub(super) fn publish_scopes<'a>(scopes: impl Iterator<Item = &'a str>) -> Option<Vec<String>> {
    let mut read = Vec::new();
    for scope in scopes {
        let listing = scope.strip_prefix("publish:")?;
        if listing != "*" && notcho_protocol::manifest::check_id(listing).is_err() {
            return None;
        }
        read.push(scope.to_owned());
    }
    read.sort();
    read.dedup();
    (!read.is_empty()).then_some(read)
}
