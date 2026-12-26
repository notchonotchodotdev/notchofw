//! The URLs the URL opener opens (spec §13.1): `NotchoHostKit`'s `OpenableURL`. The core checked
//! each one; the host checks the scheme again, since the Windows shell would also open a path or
//! any registered scheme it is handed.

use notcho_hostkit::urls::openable_url;

#[test]
fn https_with_a_host_and_mailto_are_opened_as_they_are() {
    for url in [
        "https://example.com",
        "https://example.com/a?b=c#d",
        "https://user@example.com:8443/",
        "https://[::1]/",
        "HTTPS://Example.com",
        "mailto:a@example.com",
        "mailto:a@example.com?subject=Hi",
        "MailTo:a@example.com",
    ] {
        assert_eq!(openable_url(url), Some(url), "{url}");
    }
}

#[test]
fn any_other_scheme_is_refused() {
    for url in [
        "http://example.com",
        "file:///C:/Windows/System32/calc.exe",
        "javascript:alert(1)",
        "ms-settings:privacy",
        "shell:startup",
        "search-ms:query=x",
        "httpss://example.com",
        "https",
        "",
    ] {
        assert_eq!(openable_url(url), None, "{url}");
    }
}

#[test]
fn a_path_without_a_scheme_is_refused() {
    for url in [
        r"C:\Windows\System32\calc.exe",
        r"\\server\share\x.exe",
        "calc.exe",
        "/tmp/x",
    ] {
        assert_eq!(openable_url(url), None, "{url}");
    }
}

#[test]
fn https_without_a_host_is_refused() {
    for url in [
        "https:",
        "https:example.com",
        "https:/example.com",
        r"https:\\example.com",
        "https://",
        "https:///path",
        "https://user@/",
        "https://:443/",
        "https://?q",
        "https://#f",
    ] {
        assert_eq!(openable_url(url), None, "{url}");
    }
}

#[test]
fn whitespace_or_a_control_character_anywhere_is_refused() {
    // The core's URLs are serialized, so percent-encoded; a raw one didn't come from it.
    for url in [
        "https://example.com/a b",
        " https://example.com",
        "https://example.com\t",
        "https://example.com/\n",
        "mailto:a@example.com\r\nBcc:b@example.com",
        "https://example.com/\u{7f}",
        "https://example.com/\0",
    ] {
        assert_eq!(openable_url(url), None, "{url:?}");
    }
}
