import CoreGraphics
import Foundation
import Testing

@testable import NotchoHostKit

// MARK: full-screen detection (S-2, ADR 0003)

private let ownPID: Int32 = 42

/// A 1512 × 982 primary display and a 1920 × 1080 one above it, in AppKit's space.
private let primary = Screen(
    id: "P", frame: CGRect(x: 0, y: 0, width: 1512, height: 982), visibleFrame: CGRect(x: 0, y: 0, width: 1512, height: 945), scale: 2,
    safeAreaTop: 0, auxiliaryTopLeft: nil, auxiliaryTopRight: nil, isBuiltin: true)
private let above = Screen(
    id: "A", frame: CGRect(x: -200, y: 982, width: 1920, height: 1080), visibleFrame: CGRect(x: -200, y: 982, width: 1920, height: 1055),
    scale: 1, safeAreaTop: 0, auxiliaryTopLeft: nil, auxiliaryTopRight: nil, isBuiltin: false)

private func window(_ bounds: CGRect, pid: Int32 = 7, owner: String = "Safari", layer: Int = 0) -> WindowInfo {
    WindowInfo(ownerPID: pid, ownerName: owner, layer: layer, bounds: bounds)
}

/// Window bounds are in CoreGraphics' space: top-left of the primary display, y down.
private let primaryCG = CGRect(x: 0, y: 0, width: 1512, height: 982)
private let aboveCG = CGRect(x: -200, y: -1080, width: 1920, height: 1080)

@Test func aWindowCoveringTheWholeDisplayIsFullScreen() {
    #expect(FullScreen.displays([window(primaryCG)], screens: [primary], ownPID: ownPID) == ["P"])
}

@Test func aWindowLargerThanTheDisplayCoversIt() {
    #expect(FullScreen.displays([window(primaryCG.insetBy(dx: -10, dy: -10))], screens: [primary], ownPID: ownPID) == ["P"])
}

@Test(arguments: [
    CGRect(x: 0, y: 0, width: 1511, height: 982), CGRect(x: 1, y: 0, width: 1511, height: 982),
    CGRect(x: 0, y: 1, width: 1512, height: 981),
    // A zoomed window fills the visible frame, below the menu bar.
    CGRect(x: 0, y: 37, width: 1512, height: 945),
])
func aWindowShortOfTheDisplayIsNot(bounds: CGRect) {
    #expect(FullScreen.displays([window(bounds)], screens: [primary], ownPID: ownPID).isEmpty)
}

/// The Window Server shows a covering window for a few ms when a full-screen app quits; our own
/// panels cover the display too; only layer 0 holds app windows.
@Test func windowsOfTheWindowServerOursOrAnotherLayerDontCount() {
    let windows = [
        window(primaryCG, pid: 99, owner: "Window Server"), window(primaryCG, pid: ownPID, owner: "Notcho"), window(primaryCG, layer: 25),
        window(primaryCG, layer: -1),
    ]
    #expect(FullScreen.displays(windows, screens: [primary], ownPID: ownPID).isEmpty)
}

@Test func eachDisplayIsJudgedApartEvenAtNegativeOrigins() {
    #expect(FullScreen.displays([window(aboveCG)], screens: [primary, above], ownPID: ownPID) == ["A"])
    #expect(FullScreen.displays([window(aboveCG), window(primaryCG)], screens: [primary, above], ownPID: ownPID) == ["P", "A"])
    #expect(FullScreen.displays([window(primaryCG)], screens: [above], ownPID: ownPID).isEmpty, "no primary: nothing to flip against")
}

@Test func aWindowListEntryIsReadFromItsDictionary() {
    let entry: [String: Any] = [
        "kCGWindowOwnerPID": 7, "kCGWindowOwnerName": "Safari", "kCGWindowLayer": 0,
        "kCGWindowBounds": ["X": 0, "Y": 0, "Width": 1512, "Height": 982],
    ]
    #expect(WindowInfo(entry) == window(primaryCG))
    var nameless = entry
    nameless["kCGWindowOwnerName"] = nil
    #expect(WindowInfo(nameless)?.ownerName == "")
    for key in ["kCGWindowOwnerPID", "kCGWindowLayer", "kCGWindowBounds"] {
        var missing = entry
        missing[key] = nil
        #expect(WindowInfo(missing) == nil)
    }
    var badBounds = entry
    badBounds["kCGWindowBounds"] = ["X": 0]
    #expect(WindowInfo(badBounds) == nil)
}

@Test func thePrimaryIsFoundWhereverItIsListed() {
    #expect(FullScreen.displays([window(aboveCG)], screens: [above, primary], ownPID: ownPID) == ["A"])
}
