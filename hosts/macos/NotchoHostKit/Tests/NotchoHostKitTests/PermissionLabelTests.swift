import NotchoHostKit  // not @testable: the app's Settings window reads the label through the public API.
import Testing

@Test func settingsLabelsAPermissionLikeTheInstallPrompt() {
    #expect(PermissionSheet.label("clipboard.read") == "Read the clipboard")
    #expect(PermissionSheet.label("fromTheFuture") == "fromTheFuture")
}
