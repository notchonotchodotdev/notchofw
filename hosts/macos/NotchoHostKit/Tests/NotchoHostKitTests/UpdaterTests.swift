import Testing

@testable import NotchoHostKit

/// Sparkle 2 as the app target wraps it, recording what the updater asks of it.
@MainActor
private final class FakeUpdates: AppUpdates {
    var calls: [String] = []
    func start() { calls.append("start") }
    func checkForUpdates() { calls.append("check") }
}

private let weather = AppMode.single(name: "Weather", plugin: "Plugins/w.notchoplugin", development: false)
/// The Info.plist keys `notcho build --app` writes from `app.updates`.
private var feed: [String: Any] {
    ["SUFeedURL": "https://example.com/appcast.xml", "SUPublicEDKey": "J9Hb4hMebM/q1U9sSv22uRo2sfvDzOIi+QXQH9+th2U="]
}

@MainActor
@Test func aStandaloneAppWithAFeedStartsSparkleAtLaunch() {
    let updates = FakeUpdates()
    let updater = Updater(mode: weather, info: feed) { updates }
    #expect(updater != nil)
    #expect(updates.calls == ["start"])
}

/// What the menu's Check for Updates… and a version mismatch in the handoff (NOT-506) call.
@MainActor
@Test func promptToUpdateChecksNowAndShowsSparklesPrompt() {
    let updates = FakeUpdates()
    let updater = Updater(mode: weather, info: feed) { updates }
    updater?.promptToUpdate()
    updater?.promptToUpdate()
    #expect(updates.calls == ["start", "check", "check"])
}

/// notcho.app updates another way (spec §2), a development build must never be replaced by a
/// release, and an app without `app.updates` has no feed: none of them makes Sparkle.
@MainActor
@Test(arguments: [
    (AppMode.shared, true), (AppMode.single(name: "Weather", plugin: "Plugins/w.notchoplugin", development: true), true), (weather, false),
])
func noUpdaterWithoutAStandaloneReleaseAndAFeed(mode: AppMode, hasFeed: Bool) {
    var made = false
    let updater = Updater(mode: mode, info: hasFeed ? feed : [:]) {
        made = true
        return FakeUpdates()
    }
    #expect(updater == nil)
    #expect(!made)
}

@MainActor
@Test func aFeedWithoutItsKeyOrNoInfoIsNoFeed() {
    #expect(Updater(mode: weather, info: ["SUFeedURL": "https://example.com/appcast.xml"]) { FakeUpdates() } == nil)
    #expect(Updater(mode: weather, info: ["SUPublicEDKey": "k"]) { FakeUpdates() } == nil)
    #expect(Updater(mode: weather, info: nil) { FakeUpdates() } == nil)
}
