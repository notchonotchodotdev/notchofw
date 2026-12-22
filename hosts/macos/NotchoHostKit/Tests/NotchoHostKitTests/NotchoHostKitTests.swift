import Testing

@testable import NotchoHostKit

@Test func versionIsSemver() {
    #expect(NotchoHostKit.version.split(separator: ".").count == 3)
}
