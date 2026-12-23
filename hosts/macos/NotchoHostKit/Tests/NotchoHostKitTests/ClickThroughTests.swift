import CoreGraphics
import Testing

@testable import NotchoHostKit

private let small = NotchShape(frame: CGRect(x: 600, y: 0, width: 300, height: 32), top: 0, bottom: 14)
private let large = NotchShape(frame: CGRect(x: 500, y: 0, width: 500, height: 200), top: 0, bottom: 32)
private func onA(_ x: CGFloat, _ y: CGFloat) -> Pointer { Pointer(display: "A", location: CGPoint(x: x, y: y)) }

@Test func enteringAndLeavingTheShapeFlipsThePanelOnce() {
    var tracker = ClickThrough()
    #expect(tracker.shapeChanged(display: "A", to: small).isEmpty, "no pointer yet")
    #expect(tracker.pointerMoved(to: onA(100, 100)).isEmpty, "the panel ignores the mouse by default")
    #expect(tracker.pointerMoved(to: onA(750, 10)) == [Change(display: "A", isOver: true)])
    #expect(tracker.pointerMoved(to: onA(760, 12)).isEmpty, "only changes are reported")
    #expect(tracker.pointerMoved(to: onA(750, 100)) == [Change(display: "A", isOver: false)])
}

@Test func theShapeGrowingUnderAStillPointerTakesIt() {
    var tracker = ClickThrough()
    _ = tracker.shapeChanged(display: "A", to: small)
    _ = tracker.pointerMoved(to: onA(750, 100))
    #expect(tracker.shapeChanged(display: "A", to: large) == [Change(display: "A", isOver: true)])
    #expect(tracker.shapeChanged(display: "A", to: small) == [Change(display: "A", isOver: false)], "and shrinking lets it go")
}

/// Hidden (full screen) or its display removed: the panel lets go.
@Test func aPanelWithNothingDrawnNeverTakesThePointer() {
    var tracker = ClickThrough()
    _ = tracker.shapeChanged(display: "A", to: small)
    _ = tracker.pointerMoved(to: onA(750, 10))
    #expect(tracker.shapeChanged(display: "A", to: nil) == [Change(display: "A", isOver: false)])
    #expect(tracker.pointerMoved(to: onA(751, 10)).isEmpty)
}

@Test func onlyThePanelOnThePointersDisplayIsHovered() {
    var tracker = ClickThrough()
    _ = tracker.shapeChanged(display: "A", to: small)
    _ = tracker.shapeChanged(display: "B", to: small)
    #expect(tracker.pointerMoved(to: onA(750, 10)) == [Change(display: "A", isOver: true)])
    // The same display-local point on B: A lets go and B takes it.
    #expect(
        tracker.pointerMoved(to: Pointer(display: "B", location: CGPoint(x: 750, y: 10)))
            == [Change(display: "A", isOver: false), Change(display: "B", isOver: true)])
    #expect(tracker.pointerMoved(to: nil) == [Change(display: "B", isOver: false)], "the pointer left every display")
}

/// A fast flick-and-click: each click is decided from where the pointer is, never from a stale
/// answer, however quickly the moves come.
@Test func fastMoveAndClickSequencesFollowEveryMove() {
    var tracker = ClickThrough()
    _ = tracker.shapeChanged(display: "A", to: small)
    for _ in 0..<5 {
        #expect(tracker.pointerMoved(to: onA(750, 10)) == [Change(display: "A", isOver: true)])
        #expect(tracker.isOver(display: "A"))
        #expect(tracker.pointerMoved(to: onA(750, 300)) == [Change(display: "A", isOver: false)])
        #expect(!tracker.isOver(display: "A"))
    }
}

@Test func compactContentAndEmptySpaceFollowTheShapeTheCoreSent() {
    // With no plugin active the core sends the notch alone: the empty space beside it is clickable.
    let notchAlone = NotchShape(frame: CGRect(x: 653, y: 0, width: 206, height: 32), top: 0, bottom: 14)
    let withSlots = NotchShape(frame: CGRect(x: 553, y: 0, width: 406, height: 32), top: 0, bottom: 14)
    var tracker = ClickThrough()
    _ = tracker.shapeChanged(display: "A", to: notchAlone)
    #expect(tracker.pointerMoved(to: onA(600, 10)).isEmpty)
    #expect(tracker.shapeChanged(display: "A", to: withSlots) == [Change(display: "A", isOver: true)])
}
