import CoreGraphics
import Foundation
import Testing

@testable import NotchoHostKit

/// Side by side in AppKit's space: A (1512 × 982) at the origin, B (1920 × 1080) to its right.
private func screen(_ id: String, _ frame: CGRect) -> Screen {
    Screen(
        id: id, frame: frame, visibleFrame: frame, scale: 2, safeAreaTop: 0, auxiliaryTopLeft: nil, auxiliaryTopRight: nil,
        isBuiltin: false)
}
private let screens = [
    screen("A", CGRect(x: 0, y: 0, width: 1512, height: 982)), screen("B", CGRect(x: 1512, y: 0, width: 1920, height: 1080)),
]
/// Display-local: 600–900 across, 32 pt down from the top.
private let notch = NotchShape(frame: CGRect(x: 600, y: 0, width: 300, height: 32), top: 0, bottom: 14)

/// A point display-local to A, in AppKit's space.
private func onA(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x, y: 982 - y) }
private func onB(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: 1512 + x, y: 1080 - y) }

/// The panels' mouse switches and the host events sent, in one log.
@MainActor
private final class Recorder: MousePanels {
    var log: [String] = []

    func takesMouse(display: String, _ takes: Bool) { log.append("\(display) \(takes ? "takes" : "ignores") the mouse") }
    func send(_ event: String) {
        let json = try? JSONSerialization.jsonObject(with: Data(event.utf8)) as? [String: Any]
        let value = json?["value"] as? [String: Any]
        let kind = value?["kind"] as? [String: Any]
        let point = (kind?["value"] as? [String: Double]).map { " \(Int($0["x"] ?? -1)),\(Int($0["y"] ?? -1))" } ?? ""
        log.append("\(value?["display"] ?? "?") \(kind?["type"] ?? "?")\(point)")
    }
}

@MainActor
private func mouse() -> (Mouse, Recorder) {
    let recorder = Recorder()
    let mouse = Mouse(panels: recorder) { recorder.send($0) }
    mouse.screens = screens
    mouse.shapeChanged(display: "A", to: notch)
    return (mouse, recorder)
}

@MainActor @Test func comingOntoTheShapeTakesTheMouseEntersAndMoves() {
    let (mouse, recorder) = mouse()
    mouse.moved(to: onA(100, 100))
    #expect(recorder.log.isEmpty, "off the shape the panel ignores the mouse and the core hears nothing")
    mouse.moved(to: onA(700, 10))
    mouse.moved(to: onA(710, 12))
    mouse.moved(to: onA(700, 100))
    #expect(recorder.log == ["A takes the mouse", "A enter", "A move 700,10", "A move 710,12", "A ignores the mouse", "A exit"])
}

/// The pointer thrown against the top of the screen sits on its top row: on the notch.
@MainActor @Test func theTopEdgeOfAScreenIsOnIt() {
    let (mouse, recorder) = mouse()
    mouse.moved(to: CGPoint(x: 700, y: 982))
    #expect(recorder.log == ["A takes the mouse", "A enter", "A move 700,0"])
    recorder.log = []
    mouse.moved(to: CGPoint(x: 700, y: 0))
    #expect(recorder.log == ["A ignores the mouse", "A exit"], "the bottom edge belongs below it")
}

@MainActor @Test func pointsAreLocalToTheDisplayTheyAreOn() {
    let (mouse, recorder) = mouse()
    mouse.shapeChanged(display: "B", to: notch)
    mouse.moved(to: onB(800, 20))
    #expect(recorder.log == ["B takes the mouse", "B enter", "B move 800,20"])
}

@MainActor @Test func aPointerOffEveryScreenLeavesTheShape() {
    let (mouse, recorder) = mouse()
    mouse.moved(to: onA(700, 10))
    recorder.log = []
    mouse.moved(to: CGPoint(x: -5, y: 500))
    #expect(recorder.log == ["A ignores the mouse", "A exit"])
}

/// The shape grows under a still pointer (hotkey, alert) or goes (hidden): decided again at once.
@MainActor @Test func aShapeChangeIsDecidedWithTheLastPointer() {
    let (mouse, recorder) = mouse()
    mouse.moved(to: onA(700, 100))
    mouse.shapeChanged(display: "A", to: NotchShape(frame: CGRect(x: 500, y: 0, width: 500, height: 200), top: 0, bottom: 32))
    mouse.shapeChanged(display: "A", to: nil)
    #expect(recorder.log == ["A takes the mouse", "A enter", "A ignores the mouse", "A exit"])
}

@MainActor @Test func aClickOnTheShapeIsAClickOnItsNotch() {
    let (mouse, recorder) = mouse()
    mouse.moved(to: onA(700, 10))
    recorder.log = []
    mouse.pressed(at: onA(701, 11))
    #expect(recorder.log == ["A click 701,11"])
}

/// A press with no move before it (a click right after a jump) is decided from where it is.
@MainActor @Test func aClickWithoutAMoveFirstIsDecidedWhereItIs() {
    let (mouse, recorder) = mouse()
    mouse.pressed(at: onA(700, 10))
    #expect(recorder.log == ["A takes the mouse", "A enter", "A click 700,10"])
}

/// Anywhere else (the menu bar, another app, another display) is outside every notch drawn.
@MainActor @Test func aClickOffTheShapeIsOutsideEveryNotchDrawn() {
    let (mouse, recorder) = mouse()
    mouse.shapeChanged(display: "B", to: notch)
    mouse.shapeChanged(display: "C", to: notch)
    mouse.shapeChanged(display: "C", to: nil)
    mouse.pressed(at: onA(100, 10))
    #expect(recorder.log == ["A clickOutside", "B clickOutside"])
}

@MainActor @Test func theDisplayThePointerIsOnIsTheScreenUnderIt() {
    let (mouse, _) = mouse()
    #expect(mouse.display(at: onA(100, 0)) == "A", "pushed against A's menu bar")
    #expect(mouse.display(at: onB(0, 500)) == "B")
    #expect(mouse.display(at: CGPoint(x: -1, y: 10)) == nil)
}
