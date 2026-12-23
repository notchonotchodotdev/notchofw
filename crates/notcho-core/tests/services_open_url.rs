//! The URLs `openUrl` accepts (spec §11.3, §13.1): `https:` and `mailto:` only, and no `mailto:`
//! that adds recipients or headers.

use notcho_core::services::open_url::Url;

fn accepted(input: &str) -> String {
    Url::parse(input)
        .unwrap_or_else(|e| panic!("{input} refused: {e}"))
        .as_str()
        .to_owned()
}

fn refused(input: &str) -> String {
    match Url::parse(input) {
        Ok(url) => panic!("{input} accepted as {}", url.as_str()),
        Err(reason) => reason,
    }
}

#[test]
fn https_urls_are_accepted_normalised() {
    assert_eq!(
        accepted("https://notchonotcho.dev"),
        "https://notchonotcho.dev/"
    );
    assert_eq!(
        accepted("HTTPS://Example.COM/a b?q=1#top"),
        "https://example.com/a%20b?q=1#top"
    );
}

#[test]
fn other_schemes_are_refused_by_name() {
    for (input, scheme) in [
        ("javascript:alert(1)", "javascript:"),
        ("file:///etc/passwd", "file:"),
        ("notch://settings", "notch:"),
        ("notcho://settings", "notcho:"),
        ("http://example.com", "http:"),
        ("ftp://example.com", "ftp:"),
        ("data:text/html,hi", "data:"),
    ] {
        let reason = refused(input);
        assert!(reason.contains(scheme), "{input}: {reason}");
        assert!(reason.contains("https: and mailto:"), "{reason}");
    }
}

#[test]
fn what_is_not_a_url_is_refused() {
    for input in [
        "",
        "example.com",
        "https://",
        "https://exa mple.com",
        "//example.com",
    ] {
        refused(input);
    }
}

#[test]
fn mailto_with_a_subject_and_body_is_accepted() {
    assert_eq!(accepted("mailto:a@example.com"), "mailto:a@example.com");
    assert_eq!(
        accepted("mailto:a@example.com,b@example.com?subject=Hi&body=Line%0D%0ATwo"),
        "mailto:a@example.com,b@example.com?subject=Hi&body=Line%0D%0ATwo"
    );
    assert_eq!(accepted("MAILTO:?Subject=Hi"), "mailto:?Subject=Hi");
}

#[test]
fn mailto_with_injected_headers_is_refused() {
    for (input, why) in [
        ("mailto:a@example.com?bcc=evil@example.com", "not bcc"),
        ("mailto:a@example.com?cc=evil@example.com", "not cc"),
        ("mailto:a@example.com?to=evil@example.com", "not to"),
        ("mailto:a@example.com?subject=Hi&X-Header=1", "not X-Header"),
        (
            "mailto:a@example.com?subject=Hi%0D%0ABcc:evil@example.com",
            "subject can't contain a line break",
        ),
        (
            "mailto:a@example.com?Subject=Hi%0aBcc:evil@example.com",
            "subject can't contain a line break",
        ),
        (
            "mailto:a@example.com%0D%0ABcc:evil@example.com",
            "address can't contain a line break",
        ),
        (
            "mailto:a@example.com%0abcc:evil@example.com",
            "address can't contain a line break",
        ),
    ] {
        let reason = refused(input);
        assert!(reason.contains(why), "{input}: {reason}");
    }
}
