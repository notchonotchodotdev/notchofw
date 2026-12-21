import Testing

@testable import NotchHostKit

@Test func versionIsSemver() {
    #expect(NotchHostKit.version.split(separator: ".").count == 3)
}
