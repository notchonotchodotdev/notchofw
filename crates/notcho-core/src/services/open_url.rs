//! The URL `openUrl` takes (spec §11.3, §13.1), checked once here so the [`UrlOpener`] port only
//! ever sees one that passed.
//!
//! [`UrlOpener`]: crate::host::UrlOpener

/// A URL a plugin may open: `https:`, or `mailto:` with at most a `subject` and a `body`, so a
/// plugin can't add recipients or headers to the mail the user sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url(String);

impl Url {
    /// Parses `input` as WHATWG URL parsing does and checks it; the error says why it was refused.
    pub fn parse(input: &str) -> Result<Self, String> {
        let url = url::Url::parse(input).map_err(|e| format!("not a URL ({e}): {input}"))?;
        match url.scheme() {
            "https" => {}
            "mailto" => check_mailto(&url)?,
            scheme => {
                return Err(format!(
                    "openUrl opens https: and mailto: URLs only, not {scheme}:"
                ));
            }
        }
        Ok(Self(url.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Refuses header fields other than `subject` and `body`, and a line break anywhere but the body,
/// which is where a mail client would read an injected header.
fn check_mailto(url: &url::Url) -> Result<(), String> {
    let line_break = |text: &str| text.contains(['\r', '\n']);
    let encoded_line_break = |text: &str| {
        let lower = text.to_ascii_lowercase();
        lower.contains("%0a") || lower.contains("%0d")
    };
    if encoded_line_break(url.path()) {
        return Err("a mailto: address can't contain a line break".to_owned());
    }
    for (name, value) in url.query_pairs() {
        match name.to_ascii_lowercase().as_str() {
            "body" => {}
            "subject" if !line_break(&value) => {}
            "subject" => return Err("a mailto: subject can't contain a line break".to_owned()),
            _ => {
                return Err(format!(
                    "a mailto: URL may set subject and body only, not {name}"
                ));
            }
        }
    }
    Ok(())
}
