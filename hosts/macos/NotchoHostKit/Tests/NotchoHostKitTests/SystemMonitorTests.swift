import CoreGraphics
import Foundation
import Testing

@testable import NotchoHostKit

private func screen(_ id: String, x: CGFloat = 0, y: CGFloat = 0) -> Screen {
    let frame = CGRect(x: x, y: y, width: 1512, height: 982)
    return Screen(
        id: id, frame: frame, visibleFrame: frame, scale: 2, safeAreaTop: 0, auxiliaryTopLeft: nil, auxiliaryTopRight: nil,
        isBuiltin: false)
}

private func covering(_ screen: Screen) -> WindowInfo {
    WindowInfo(ownerPID: 7, ownerName: "Safari", layer: 0, bounds: CGRect(origin: .zero, size: screen.frame.size))
}

/// The screens and windows the monitor reads, set by the test.
@MainActor
private final class FakeReadings: SystemReadings {
    var screens: [Screen] = [screen("P")]
    var windows: [WindowInfo] = []
    var windowReads = 0

    func readScreens() -> [Screen] { screens }

    func readWindows() -> [WindowInfo] {
        windowReads += 1
        return windows
    }
}

@MainActor
private final class Harness {
    let readings = FakeReadings()
    var sent: [String] = []
    lazy var monitor = SystemMonitor(readings: readings, ownPID: 1) { [unowned self] in sent.append($0) }
}

private func fullScreen(_ display: String, _ on: Bool) -> String {
    HostEvents.system(.fullScreenChanged(display: display, on: on))
}

private func displays(_ screens: [Screen]) -> String { HostEvents.displaysChanged(Displays.report(screens)) }

@Test func systemEventsEncodeAsTheProtocolsSystemEvent() {
    #expect(HostEvents.system(.willSleep) == #"{"type":"system","value":{"type":"willSleep"}}"#)
    #expect(HostEvents.system(.didWake) == #"{"type":"system","value":{"type":"didWake"}}"#)
    #expect(HostEvents.system(.screenLocked) == #"{"type":"system","value":{"type":"screenLocked"}}"#)
    #expect(HostEvents.system(.screenUnlocked) == #"{"type":"system","value":{"type":"screenUnlocked"}}"#)
    #expect(HostEvents.system(.clockChanged) == #"{"type":"system","value":{"type":"clockChanged"}}"#)
    #expect(
        HostEvents.system(.fullScreenChanged(display: "P", on: true))
            == #"{"type":"system","value":{"type":"fullScreenChanged","value":{"display":"P","on":true}}}"#)
}

@Test func displaysChangedCarriesTheReportedDisplays() {
    let event = HostEvents.displaysChanged(Displays.report([screen("P")]))
    #expect(event.hasPrefix(#"{"type":"displaysChanged","value":[{"#))
    #expect(event.contains(#""id":"P""#))
}

@MainActor
@Test func startingReportsTheDisplaysAndWhichAreFullScreen() {
    let h = Harness()
    h.readings.windows = [covering(h.readings.screens[0])]
    h.monitor.start()
    #expect(h.sent == [displays(h.readings.screens), fullScreen("P", true)])
}

@MainActor
@Test func startingWithNoFullScreenSaysNothingOfIt() {
    let h = Harness()
    h.monitor.start()
    #expect(h.sent == [displays(h.readings.screens)])
}

/// S-3 (ADR 0004): nothing prevents App Nap; did-wake is forwarded at once.
@MainActor
@Test(arguments: [
    (SystemChange.willSleep, SystemEvent.willSleep), (.didWake, .didWake), (.screenLocked, .screenLocked),
    (.screenUnlocked, .screenUnlocked), (.clockChanged, .clockChanged),
])
func systemChangesAreForwarded(change: SystemChange, event: SystemEvent) {
    let h = Harness()
    h.monitor.handle(change)
    #expect(h.sent == [HostEvents.system(event)])
    #expect(h.readings.windowReads == 0)
}

@MainActor
@Test func aSpaceOrAppChangeReportsOnlyWhatChanged() {
    let h = Harness()
    h.monitor.start()
    h.sent = []
    h.monitor.handle(.spaceOrAppChanged)
    #expect(h.sent.isEmpty)
    h.readings.windows = [covering(h.readings.screens[0])]
    h.monitor.handle(.spaceOrAppChanged)
    h.monitor.handle(.spaceOrAppChanged)
    #expect(h.sent == [fullScreen("P", true)])
    h.readings.windows = []
    h.monitor.handle(.spaceOrAppChanged)
    #expect(h.sent == [fullScreen("P", true), fullScreen("P", false)])
}

@MainActor
@Test func newScreenParametersReportChangedDisplaysAndRecheckFullScreen() {
    let h = Harness()
    h.monitor.start()
    h.sent = []
    h.monitor.handle(.screenParametersChanged)
    #expect(h.sent.isEmpty, "the same displays aren't reported again")
    let second = screen("S", x: 1512)
    h.readings.screens.append(second)
    h.readings.windows = [WindowInfo(ownerPID: 7, ownerName: "Safari", layer: 0, bounds: CGRect(x: 1512, y: 0, width: 1512, height: 982))]
    h.monitor.handle(.screenParametersChanged)
    #expect(h.sent == [displays(h.readings.screens), fullScreen("S", true)])
}

@MainActor
@Test func aDisplayThatGoesIsForgottenAndStartsOverWhenItReturns() {
    let h = Harness()
    h.readings.windows = [covering(h.readings.screens[0])]
    h.monitor.start()
    let screens = h.readings.screens
    h.readings.screens = [screen("Q")]
    h.readings.windows = []
    h.monitor.handle(.screenParametersChanged)
    h.readings.screens = screens
    h.monitor.handle(.screenParametersChanged)
    #expect(h.sent.last == displays(screens), "back without full screen: nothing to report")
    h.readings.windows = [covering(screens[0])]
    h.monitor.handle(.spaceOrAppChanged)
    #expect(h.sent.last == fullScreen("P", true))
}

/// A mirror or Sidecar display isn't reported, so the core hears nothing of its full screen.
@MainActor
@Test func onlyReportedDisplaysAreJudged() {
    let h = Harness()
    var mirror = screen("M", x: 1512)
    mirror.mirrorsAnother = true
    h.readings.screens.append(mirror)
    h.readings.windows = [WindowInfo(ownerPID: 7, ownerName: "Safari", layer: 0, bounds: CGRect(x: 1512, y: 0, width: 1512, height: 982))]
    h.monitor.start()
    #expect(h.sent == [displays(h.readings.screens)])
}

@MainActor
@Test func aMirrorThatStopsMirroringIsReportedInFullScreen() {
    let h = Harness()
    var mirror = screen("M", x: 1512)
    mirror.mirrorsAnother = true
    h.readings.screens.append(mirror)
    h.readings.windows = [WindowInfo(ownerPID: 7, ownerName: "Safari", layer: 0, bounds: CGRect(x: 1512, y: 0, width: 1512, height: 982))]
    h.monitor.start()
    h.readings.screens[1].mirrorsAnother = false
    h.monitor.handle(.screenParametersChanged)
    #expect(h.sent.last == fullScreen("M", true))
}
