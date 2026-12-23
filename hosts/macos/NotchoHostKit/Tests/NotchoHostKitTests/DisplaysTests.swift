import CoreGraphics
import Foundation
import Testing

@testable import NotchoHostKit

private let builtInID = "37D8832A-2D66-02CA-B9F7-8F30A301B230"
private let externalID = "5A1F9C3E-0000-4000-8000-000000000001"

/// A 14" MacBook Pro, the primary display, with its notch and a 32 pt menu bar.
private let builtIn = Screen(
    id: builtInID, frame: CGRect(x: 0, y: 0, width: 1512, height: 982),
    visibleFrame: CGRect(x: 0, y: 70, width: 1512, height: 880), scale: 2, safeAreaTop: 32,
    auxiliaryTopLeft: CGRect(x: 0, y: 950, width: 653, height: 32),
    auxiliaryTopRight: CGRect(x: 859, y: 950, width: 653, height: 32), isBuiltin: true)

/// A 1x external display above the built-in one, with a 25 pt menu bar.
private let external = Screen(
    id: externalID, frame: CGRect(x: 0, y: 982, width: 1920, height: 1080),
    visibleFrame: CGRect(x: 0, y: 982, width: 1920, height: 1055), scale: 1, safeAreaTop: 0,
    auxiliaryTopLeft: nil, auxiliaryTopRight: nil, isBuiltin: false)

private let builtInDisplay = Display(
    id: builtInID, bounds: CGRect(x: 0, y: 0, width: 1512, height: 982), scale: 2,
    notch: CGRect(x: 653, y: 0, width: 206, height: 32), menuBarHeight: 32, isBuiltin: true)

private let externalDisplay = Display(
    id: externalID, bounds: CGRect(x: 0, y: -1080, width: 1920, height: 1080), scale: 1, notch: nil,
    menuBarHeight: 25, isBuiltin: false)

@Test func everyScreenIsReportedInTheCoresSpace() {
    #expect(Displays.report([builtIn, external]) == [builtInDisplay, externalDisplay])
}

/// The core picks the notch display and falls back (T-408); the host reports what is connected.
@Test func clamshellModeReportsOnlyTheExternalDisplays() {
    var alone = external
    alone.frame.origin.y = 0
    alone.visibleFrame.origin.y = 0
    let reported = Displays.report([alone])
    #expect(reported.map(\.id) == [externalID])
    #expect(reported[0].bounds == CGRect(x: 0, y: 0, width: 1920, height: 1080), "the external display is now the primary")
}

@Test func noScreensReportNoDisplays() {
    #expect(Displays.report([]).isEmpty)
}

@Test func sidecarAndMirroringDisplaysAreLeftOut() {
    var sidecar = external
    sidecar.isSidecar = true
    var mirror = external
    mirror.mirrorsAnother = true
    #expect(Displays.report([builtIn, sidecar, mirror]) == [builtInDisplay])
}

/// The primary is the screen at AppKit's origin, wherever it is in the list.
@Test func thePrimaryAnchorsTheGlobalSpaceWhateverItsPlace() {
    #expect(Displays.report([external, builtIn]) == [externalDisplay, builtInDisplay])
}

@Test func aScaleChangeIsReportedUnderTheSameID() {
    var scaled = builtIn
    scaled.scale = 1
    scaled.frame.size = CGSize(width: 1800, height: 1169)
    scaled.visibleFrame = CGRect(x: 0, y: 0, width: 1800, height: 1131)
    scaled.auxiliaryTopLeft = CGRect(x: 0, y: 1131, width: 777.5, height: 38)
    scaled.auxiliaryTopRight = CGRect(x: 1022.5, y: 1131, width: 777.5, height: 38)
    scaled.safeAreaTop = 38
    let display = Displays.report([scaled])[0]
    #expect(display.id == builtInID)
    #expect(display.scale == 1)
    #expect(display.notch == CGRect(x: 777.5, y: 0, width: 245, height: 38))
    #expect(display.menuBarHeight == 38)
}

/// A hidden menu bar leaves the whole height visible; whatever the visible frame says, the menu
/// bar stays between nothing and the display's height (spec §6.1).
@Test(arguments: [
    (CGRect(x: 0, y: 0, width: 1512, height: 982), CGFloat(0)),
    (CGRect(x: 0, y: 0, width: 1512, height: 1000), CGFloat(0)),
    (CGRect(x: 0, y: -200, width: 1512, height: 100), CGFloat(982)),
])
func theMenuBarHeightStaysWithinTheDisplay(visibleFrame: CGRect, menuBarHeight: CGFloat) {
    var screen = builtIn
    screen.visibleFrame = visibleFrame
    #expect(Displays.report([screen])[0].menuBarHeight == menuBarHeight)
}

/// The displays as protocol JSON (spec §14.2): flat rects, a string id, `notch` null when absent.
@Test func displaysEncodeAsTheProtocolsDisplayInfo() throws {
    let encoder = JSONEncoder()
    encoder.outputFormatting = .sortedKeys
    let json = String(decoding: try encoder.encode([builtInDisplay, externalDisplay]), as: UTF8.self)
    #expect(
        json
            == #"[{"bounds":{"height":982,"width":1512,"x":0,"y":0},"id":"\#(builtInID)","isBuiltin":true,"#
            + #""menuBarHeight":32,"notch":{"height":32,"width":206,"x":653,"y":0},"scale":2},"#
            + #"{"bounds":{"height":1080,"width":1920,"x":0,"y":-1080},"id":"\#(externalID)","isBuiltin":false,"#
            + #""menuBarHeight":25,"notch":null,"scale":1}]"#)
}
