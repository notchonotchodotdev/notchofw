import CoreGraphics
import Foundation
import Testing

@testable import NotchoHostKit

/// A 14" MacBook Pro at AppKit's origin, and a 1x external display to its right, 98 pt higher.
private let builtIn = Screen(
    id: "B", frame: CGRect(x: 0, y: 0, width: 1512, height: 982), visibleFrame: CGRect(x: 0, y: 0, width: 1512, height: 950),
    scale: 2, safeAreaTop: 32, auxiliaryTopLeft: CGRect(x: 0, y: 950, width: 653, height: 32),
    auxiliaryTopRight: CGRect(x: 859, y: 950, width: 653, height: 32), isBuiltin: true)
private let external = Screen(
    id: "E", frame: CGRect(x: 1512, y: 0, width: 1920, height: 1080), visibleFrame: CGRect(x: 1512, y: 0, width: 1920, height: 1055),
    scale: 1, safeAreaTop: 0, auxiliaryTopLeft: nil, auxiliaryTopRight: nil, isBuiltin: false)

/// A state frame as the core writes it; `frame` is in the core's top-left global space.
private func state(_ display: String, _ type: String = "idle", seq: UInt64 = 1, frame: CGRect) -> Frame {
    let json = """
        {"seq":\(seq),"state":{"type":"\(type)"},"display":"\(display)",\
        "frame":{"x":\(frame.minX),"y":\(frame.minY),"width":\(frame.width),"height":\(frame.height)},\
        "animation":{"type":"none"},\
        "appearance":{"cornerRadius":{"compact":{"top":6,"bottom":14},"expanded":{"top":8,"bottom":32}}},\
        "visible":{"compact":null,"expanded":null}}
        """
    return Frame(state: json)!
}

/// What the panels were told, in order.
@MainActor
private final class FakeHost: PanelHosting {
    enum Call: Equatable {
        case show(String, CGRect, NotchShape)
        case hide(String)
    }

    var calls: [Call] = []
    var looks: [NotchLook] = []
    /// The shapes reported for click-through, in order; `nil` for none.
    var targets: [NotchShape?] = []

    var shapes: [NotchShape] { calls.compactMap { if case .show(_, _, let shape) = $0 { shape } else { nil } } }
    var frames: [CGRect] { calls.compactMap { if case .show(_, let frame, _) = $0 { frame } else { nil } } }

    func show(display: String, frame: CGRect, look: NotchLook) {
        calls.append(.show(display, frame, look.shape))
        looks.append(look)
    }
    func hide(display: String) { calls.append(.hide(display)) }
}

@MainActor
private func panels(_ screens: [Screen] = [builtIn, external]) -> (NotchPanels, FakeHost, (([Screen]) -> Void)) {
    let host = FakeHost()
    var current = screens
    let panels = NotchPanels(screens: { current }, host: host, shapeChanged: { _, shape in host.targets.append(shape) })
    return (panels, host, { current = $0 })
}

@MainActor @Test func aPanelCoversTheTopOfItsDisplayAndDrawsTheShapeDisplayLocal() {
    let (panels, host, _) = panels()
    panels.present(state("B", frame: CGRect(x: 653, y: 0, width: 206, height: 32)))
    #expect(
        host.calls == [
            .show(
                "B", CGRect(x: 0, y: 982 - 424, width: 1512, height: 424),
                NotchShape(frame: CGRect(x: 653, y: 0, width: 206, height: 32), top: 6, bottom: 14))
        ])
}

/// The external display's top is 98 pt above the primary's: 98 pt up in the core's space.
@MainActor @Test func aPanelOnAnotherDisplayTakesTheShapeOutOfTheGlobalSpace() {
    let (panels, host, _) = panels()
    panels.present(state("E", frame: CGRect(x: 1512 + 860, y: -98, width: 200, height: 32)))
    #expect(
        host.calls == [
            .show(
                "E", CGRect(x: 1512, y: 1080 - 424, width: 1920, height: 424),
                NotchShape(frame: CGRect(x: 860, y: 0, width: 200, height: 32), top: 6, bottom: 14))
        ])
}

@MainActor @Test func theOpenPanelTakesTheExpandedRadii() {
    let (panels, host, _) = panels()
    for type in ["expanding", "expanded"] {
        panels.present(state("B", type, seq: type == "expanding" ? 1 : 2, frame: CGRect(x: 516, y: 0, width: 480, height: 200)))
    }
    let open = NotchShape(frame: CGRect(x: 516, y: 0, width: 480, height: 200), top: 8, bottom: 32)
    #expect(host.shapes == [open, open])
}

@MainActor @Test func peekAndCollapsingKeepTheCompactRadii() {
    let (panels, host, _) = panels()
    panels.present(state("B", "peek", frame: CGRect(x: 649, y: 0, width: 214, height: 36)))
    panels.present(state("B", "collapsing", frame: CGRect(x: 653, y: 0, width: 206, height: 32)))
    #expect(host.shapes.map(\.bottom) == [14, 14])
}

/// Full screen or a locked screen: nothing is drawn, and the panel goes.
@MainActor @Test func aHiddenNotchHidesItsPanel() {
    let (panels, host, _) = panels()
    panels.present(state("B", "hidden", frame: CGRect(x: 653, y: 0, width: 206, height: 32)))
    #expect(host.calls == [.hide("B")])
}

@MainActor @Test func renderFramesAndFramesItCantReadAreIgnored() {
    let (panels, host, _) = panels()
    panels.present(Frame(render: #"{"seq":1,"plugin":"p","slots":{}}"#)!)
    panels.present(Frame(state: #"{"seq":2,"display":"B","state":{"type":"sideways"}}"#)!)
    panels.present(Frame(state: #"{"seq":3,"display":"B"}"#)!)
    #expect(host.calls.isEmpty)
}

/// The core may name a display the host no longer reports, or one that mirrors another.
@MainActor @Test func aFrameForADisplayNotConnectedHidesItsPanel() {
    var mirror = external
    mirror.mirrorsAnother = true
    let (panels, host, _) = panels([builtIn, mirror])
    panels.present(state("E", frame: CGRect(x: 2372, y: -98, width: 200, height: 32)))
    panels.present(state("X", frame: CGRect(x: 0, y: 0, width: 200, height: 32)))
    #expect(host.calls == [.hide("E"), .hide("X")])
}

/// S-1 saw panels stay off-centre after a display change: every change places each panel again.
@MainActor @Test func newScreenParametersPlaceEveryPanelAgain() {
    let (panels, host, setScreens) = panels()
    panels.present(state("B", frame: CGRect(x: 653, y: 0, width: 206, height: 32)))
    panels.present(state("E", frame: CGRect(x: 2372, y: -98, width: 200, height: 32)))
    host.calls = []
    var moved = external
    moved.frame.origin = CGPoint(x: -1920, y: 0)
    setScreens([builtIn, moved])
    panels.screensChanged()
    #expect(
        host.calls == [
            .show(
                "B", CGRect(x: 0, y: 558, width: 1512, height: 424),
                NotchShape(frame: CGRect(x: 653, y: 0, width: 206, height: 32), top: 6, bottom: 14)),
            .show(
                "E", CGRect(x: -1920, y: 656, width: 1920, height: 424),
                NotchShape(frame: CGRect(x: 4292, y: 0, width: 200, height: 32), top: 6, bottom: 14)),
        ], "the old frame stays until the core sends one for the new layout")
    host.calls = []
    setScreens([builtIn])
    panels.screensChanged()
    #expect(host.calls.contains(.hide("E")), "a display unplugged loses its panel")
}

/// A display shorter than the panel's height gets a panel as tall as itself.
@MainActor @Test func aPanelIsNeverTallerThanItsDisplay() {
    var short = builtIn
    short.frame.size.height = 300
    short.visibleFrame = short.frame
    short.safeAreaTop = 0
    let (panels, host, _) = panels([short])
    panels.present(state("B", frame: CGRect(x: 656, y: 0, width: 200, height: 32)))
    #expect(host.frames == [CGRect(x: 0, y: 0, width: 1512, height: 300)])
}

/// Click-through follows the shape each panel draws, and none once it is hidden (ADR 0002).
@MainActor @Test func eachShapeDrawnIsReportedForClickThrough() {
    let (panels, host, _) = panels()
    panels.present(state("B", frame: CGRect(x: 653, y: 0, width: 206, height: 32)))
    panels.present(state("B", "hidden", seq: 2, frame: CGRect(x: 653, y: 0, width: 206, height: 32)))
    #expect(host.targets == [NotchShape(frame: CGRect(x: 653, y: 0, width: 206, height: 32), top: 6, bottom: 14), nil])
}
