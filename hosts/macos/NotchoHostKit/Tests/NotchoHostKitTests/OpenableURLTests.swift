import Testing

@testable import NotchoHostKit

@Test(arguments: ["https://example.com/a?b=c", "HTTPS://example.com", "mailto:a@example.com?subject=Hi"])
func httpsAndMailtoOpen(url: String) {
    #expect(OpenableURL.parse(url)?.absoluteString == url)
}

/// The core checks every URL first; the host refuses the rest again, as defence in depth.
@Test(arguments: [
    "http://example.com", "file:///etc/passwd", "javascript:alert(1)", "x-apple.systempreferences:", "", "example.com",
    "https:no-host",
])
func everyOtherURLIsRefused(url: String) {
    #expect(OpenableURL.parse(url) == nil)
}
