import CoreGraphics
import Testing

@testable import NotchoHostKit

/// A 14" MacBook Pro's notch, display-local: 206 × 32 pt at x 653.
private let notch = CGRect(x: 653, y: 0, width: 206, height: 32)

/// At the largest compact width, 120 pt a side (spec §9.1), each tree gets the slot less the 12 pt
/// inset from the shape's outer edge, beside the notch and as tall as it.
@Test func atTheMaximumWidthEachSlotIsBesideTheNotchAndAsTallAsIt() {
    let shape = CGRect(x: notch.minX - 120, y: 0, width: notch.width + 240, height: 32)
    let slots = CompactSlots(shape: shape, notch: notch)
    #expect(slots.leading == CGRect(x: 12, y: 0, width: 108, height: 32))
    #expect(slots.trailing == CGRect(x: 326, y: 0, width: 108, height: 32))
}

/// Peek grows the shape 4 pt sideways and down; the trees stay as tall as the notch, so content
/// taller than it is cut at the notch's bottom, never drawn over the peek edge.
@Test func atPeekTheSlotsWidenButStayAsTallAsTheNotch() {
    let shape = CGRect(x: notch.minX - 84, y: 0, width: notch.width + 168, height: 36)
    let slots = CompactSlots(shape: shape, notch: notch)
    #expect(slots.leading == CGRect(x: 12, y: 0, width: 72, height: 32))
    #expect(slots.trailing == CGRect(x: 290, y: 0, width: 72, height: 32))
}

/// On a display without a notch the shape is the 200 × 32 pt island with a slot either side.
@Test func onAnIslandTheSlotsAreBesideTheIsland() {
    let shape = CGRect(x: 700, y: 0, width: 360, height: 32)
    let slots = CompactSlots(shape: shape, notch: nil)
    #expect(slots.leading == CGRect(x: 12, y: 0, width: 68, height: 32))
    #expect(slots.trailing == CGRect(x: 280, y: 0, width: 68, height: 32))
}

/// A shape cut by the screen's edge, or a slot narrower than the inset, leaves its tree less room
/// or none: what overflows is clipped, never drawn over the notch.
@Test func aSlotCutByTheScreenEdgeOrNarrowerThanTheInsetOverflowsIntoNothing() {
    let cut = CompactSlots(shape: CGRect(x: 0, y: 0, width: 90 + 50, height: 32), notch: CGRect(x: 40, y: 0, width: 50, height: 32))
    #expect(cut.leading == CGRect(x: 12, y: 0, width: 28, height: 32))
    let narrow = CompactSlots(shape: CGRect(x: 653 - 8, y: 0, width: 222, height: 32), notch: notch)
    #expect(narrow.leading.width == 0)
    #expect(narrow.trailing.width == 0)
}

/// The expanded slot animates in and out (spec §15.5) when it shows another tree owner: it opens,
/// closes, turns to another page or a new run; a newer tree of the same one just redraws.
@Test func theExpandedSlotTransitionsWhenItsOwnerChanges() {
    let a = PanelContent(owners: [.expanded: SlotOwner(plugin: "a", run: 0)])
    #expect(a.expandedTransitions(from: PanelContent()))
    #expect(PanelContent().expandedTransitions(from: a))
    #expect(PanelContent(owners: [.expanded: SlotOwner(plugin: "b", run: 0)]).expandedTransitions(from: a))
    #expect(PanelContent(owners: [.expanded: SlotOwner(plugin: "a", run: 1)]).expandedTransitions(from: a))
    #expect(!PanelContent(revisions: [.expanded: 3], owners: a.owners).expandedTransitions(from: a))
    #expect(!PanelContent(owners: [.compactLeading: SlotOwner(plugin: "a", run: 0)]).expandedTransitions(from: PanelContent()))
}
