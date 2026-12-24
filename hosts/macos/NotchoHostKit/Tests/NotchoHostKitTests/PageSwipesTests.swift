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
    #expect(swipes.scrolled(display: "A", .began, dx: -5, dy: 0))
    #expect(swipes.scrolled(display: "A", .changed, dx: -30, dy: 2))
    #expect(sent().isEmpty, "not far enough yet")
    #expect(swipes.scrolled(display: "A", .changed, dx: -10, dy: 0))
    #expect(swipes.scrolled(display: "A", .changed, dx: -200, dy: 0))
    #expect(swipes.scrolled(display: "A", .ended, dx: 0, dy: 0))
    #expect(sent() == [right], "one page per swipe, however far")
    _ = swipes.scrolled(display: "A", .began, dx: 45, dy: 0)
    _ = swipes.scrolled(display: "A", .ended, dx: 0, dy: 0)
    #expect(sent() == [right, left])
}

/// A mostly vertical scroll is a list's, never a page turn.
@MainActor @Test func aVerticalScrollStaysWithTheContent() {
    let (swipes, sent) = swipes()
    #expect(swipes.scrolled(display: "A", .began, dx: 3, dy: 12) == false)
    #expect(swipes.scrolled(display: "A", .changed, dx: 60, dy: 0) == false, "the gesture stays vertical")
    #expect(swipes.scrolled(display: "A", .ended, dx: 0, dy: 0) == false)
    #expect(sent().isEmpty)
}

/// Only the open panel turns pages; a closed notch, another display's swipe, a wheel without
/// phases and the momentum after a swipe do nothing.
@MainActor @Test func onlyASwipeInAnOpenPanelTurnsAPage() {
    let (swipes, sent) = swipes()
    #expect(swipes.scrolled(display: "B", .began, dx: -80, dy: 0) == false)
    #expect(swipes.scrolled(display: "A", .none, dx: -80, dy: 0) == false)
    #expect(swipes.scrolled(display: "A", .momentum, dx: -80, dy: 0) == false)
    #expect(swipes.scrolled(display: "A", .changed, dx: -80, dy: 0) == false, "no gesture began")
    swipes.present(state("A", "collapsing", seq: 2))
    #expect(swipes.scrolled(display: "A", .began, dx: -80, dy: 0) == false)
    swipes.present(Frame(render: #"{"seq":3,"plugin":"p","revision":1,"slots":{}}"#)!)
    #expect(sent().isEmpty)
}

@MainActor @Test func aSwipeThatTurnedConsumesItsEndOnly() {
    let (swipes, _) = swipes()
    _ = swipes.scrolled(display: "A", .began, dx: -80, dy: 0)
    #expect(swipes.scrolled(display: "A", .ended, dx: 0, dy: 0))
    #expect(swipes.scrolled(display: "A", .ended, dx: 0, dy: 0) == false, "the gesture is over")
}
