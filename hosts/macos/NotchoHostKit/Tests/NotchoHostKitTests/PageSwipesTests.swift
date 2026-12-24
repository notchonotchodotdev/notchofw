import Foundation
import Testing

@testable import NotchoHostKit

private func state(_ display: String, _ type: String, seq: UInt64 = 1) -> Frame {
    let value = ["expanding", "expanded"].contains(type) ? #","value":{"openedBy":"user","focused":false}"# : ""
    let json = """
        {"seq":\(seq),"state":{"type":"\(type)"\(value)},"display":"\(display)",\
        "frame":{"x":0,"y":0,"width":200,"height":32},"animation":{"type":"none"},\
        "appearance":{"cornerRadius":{"compact":{"top":0,"bottom":14},"expanded":{"top":0,"bottom":32}}}}
        """
    return Frame(state: json)!
}

private let left = HostEvents.key(.left, modifiers: [])
private let right = HostEvents.key(.right, modifiers: [])

@MainActor
private func swipes(open display: String? = "A") -> (PageSwipes, () -> [String]) {
    var sent: [String] = []
    let swipes = PageSwipes { sent.append($0) }
    if let display { swipes.present(state(display, "expanded")) }
    return (swipes, { sent })
}

/// A swipe turns the open panel's page as the arrow keys do (spec §9.2): fingers moving left show
/// the next page, right the previous one. The core keeps the page order and stops at the ends, so
/// one page, or a swipe past the last, changes nothing there.
@MainActor @Test func aHorizontalSwipeTurnsOnePageAsAnArrowKeyDoes() {
    let (swipes, sent) = swipes()
    #expect(swipes.scrolled(display: "A", .changed, dx: -5, dy: 0) == false, "no gesture began")
    _ = swipes.scrolled(display: "A", .began, dx: -5, dy: 0)
    _ = swipes.scrolled(display: "A", .changed, dx: -30, dy: 2)
    #expect(sent().isEmpty, "not far enough yet")
    #expect(swipes.scrolled(display: "A", .changed, dx: -10, dy: 0))
    #expect(swipes.scrolled(display: "A", .changed, dx: -200, dy: 0))
    _ = swipes.scrolled(display: "A", .ended, dx: 0, dy: 0)
    #expect(sent() == [right], "one page per swipe, however far")
    _ = swipes.scrolled(display: "A", .began, dx: 45, dy: 0)
    _ = swipes.scrolled(display: "A", .ended, dx: 0, dy: 0)
    #expect(sent() == [right, left])
}

/// The content sees every gesture begin and end, and its moves until the swipe turns a page, so a
/// gesture that turns out vertical (a `List` scroll) is whole; only the moves from the turn on are
/// the swipe's.
@MainActor @Test func onlyTheMovesFromTheTurnOnAreConsumed() {
    let (swipes, _) = swipes()
    #expect(swipes.scrolled(display: "A", .began, dx: -2, dy: 0) == false)
    #expect(swipes.scrolled(display: "A", .changed, dx: -20, dy: 0) == false, "sideways, not far enough")
    #expect(swipes.scrolled(display: "A", .changed, dx: -20, dy: 0))
    #expect(swipes.scrolled(display: "A", .changed, dx: 0, dy: 90), "the swipe keeps its gesture")
    #expect(swipes.scrolled(display: "A", .ended, dx: 0, dy: 0) == false)
    #expect(swipes.scrolled(display: "A", .changed, dx: -80, dy: 0) == false, "the gesture is over")
}

/// A mostly vertical scroll is a list's, never a page turn, even if it starts a little sideways.
@MainActor @Test func aVerticalScrollStaysWithTheContent() {
    let (swipes, sent) = swipes()
    #expect(swipes.scrolled(display: "A", .began, dx: -3, dy: 0) == false)
    #expect(swipes.scrolled(display: "A", .changed, dx: -3, dy: 12) == false)
    #expect(swipes.scrolled(display: "A", .changed, dx: 60, dy: 0) == false, "the gesture stays vertical")
    #expect(swipes.scrolled(display: "A", .ended, dx: 0, dy: 0) == false)
    #expect(sent().isEmpty)
}

/// Only the open panel turns pages; a closed notch, another display's swipe, a wheel without
/// phases and the momentum after a swipe do nothing.
@MainActor @Test func onlyASwipeInAnOpenPanelTurnsAPage() {
    let (swipes, sent) = swipes()
    _ = swipes.scrolled(display: "B", .began, dx: 0, dy: 0)
    #expect(swipes.scrolled(display: "B", .changed, dx: -80, dy: 0) == false)
    #expect(swipes.scrolled(display: "A", .none, dx: -80, dy: 0) == false)
    #expect(swipes.scrolled(display: "A", .momentum, dx: -80, dy: 0) == false)
    swipes.present(state("A", "collapsing", seq: 2))
    _ = swipes.scrolled(display: "A", .began, dx: -80, dy: 0)
    swipes.present(Frame(render: #"{"seq":3,"plugin":"p","revision":1,"slots":{}}"#)!)
    #expect(sent().isEmpty)
}

/// AppKit's phase flags as a `SwipePhase`: momentum first, then began, changed, ended (or cancelled).
@Test func aScrollsPhaseFlagsMapToASwipePhase() {
    let phase = { (momentum: Bool, began: Bool, changed: Bool, ended: Bool) in
        SwipePhase(momentum: momentum, began: began, changed: changed, ended: ended)
    }
    #expect(phase(true, true, true, true) == .momentum)
    #expect(phase(false, true, true, true) == .began)
    #expect(phase(false, false, true, true) == .changed)
    #expect(phase(false, false, false, true) == .ended)
    #expect(phase(false, false, false, false) == .none)
}

/// Deltas follow the fingers whatever the scrolling direction setting: natural scrolling reports
/// them as they are, the other setting reversed.
@Test func deltasFollowTheFingers() {
    #expect(PageSwipes.fingers(dx: 3, dy: -4, invertedFromDevice: true) == (3, -4))
    #expect(PageSwipes.fingers(dx: 3, dy: -4, invertedFromDevice: false) == (-3, 4))
}
