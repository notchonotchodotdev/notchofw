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
private func state(
    _ display: String, _ type: String = "idle", seq: UInt64 = 1, frame: CGRect, visible: String = #"{"compact":null,"page":null}"#,
    openedBy: String? = nil
) -> Frame {
    let value = openedBy.map { #","value":{"openedBy":"\#($0)","focused":false}"# } ?? ""
    let json = """
        {"seq":\(seq),"state":{"type":"\(type)"\(value)},"display":"\(display)",\
        "frame":{"x":\(frame.minX),"y":\(frame.minY),"width":\(frame.width),"height":\(frame.height)},\
        "animation":{"type":"none"},\
        "appearance":{"cornerRadius":{"compact":{"top":6,"bottom":14},"expanded":{"top":8,"bottom":32}}},\
        "visible":\(visible)}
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

    /// What each display's notch was filled with, in order.
    var fills: [(String, PanelContent)] = []

    func fill(display: String, content: PanelContent) { fills.append((display, content)) }

    /// What VoiceOver was told, in order.
    var announcements: [String] = []

    func announce(_ text: String) { announcements.append(text) }
}

@MainActor
private func panels(
    _ screens: [Screen] = [builtIn, external], images: ImageStore = ImageStore()
) -> (NotchPanels, FakeHost, (([Screen]) -> Void)) {
    let host = FakeHost()
    var current = screens
    let panels = NotchPanels(
        screens: { current }, host: host, icons: generatedIcons, images: images,
        shapeChanged: { _, shape in host.targets.append(shape) })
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

/// A guest app (spec §15.8) draws no notch: its panels hide, and show again once it hosts.
@MainActor @Test func panelsThatDontDrawHideUntilTheyDrawAgain() {
    let (panels, host, _) = panels()
    panels.drawing = false
    panels.present(state("B", frame: CGRect(x: 653, y: 0, width: 206, height: 32)))
    #expect(host.calls == [.hide("B")])
    #expect(host.targets == [nil])
    panels.drawing = true
    #expect(
        host.calls.last
            == .show(
                "B", CGRect(x: 0, y: 982 - 424, width: 1512, height: 424),
                NotchShape(frame: CGRect(x: 653, y: 0, width: 206, height: 32), top: 6, bottom: 14)))
    panels.drawing = false
    #expect(host.calls.last == .hide("B"))
}

@MainActor @Test func framesItCantReadAreIgnored() {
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

/// A render frame of `plugin` with `slots` (JSON object members).
private func render(_ plugin: String, seq: UInt64, _ slots: String) -> Frame {
    Frame(render: #"{"seq":\#(seq),"plugin":"\#(plugin)","revision":\#(seq),"slots":{\#(slots)}}"#)!
}

private func text(_ value: String) -> String { #"{"type":"Text","props":{"value":"\#(value)"}}"# }

private func texts(_ content: PanelContent) -> [String?] {
    [content.compactLeading, content.compactTrailing, content.expanded].map { node in
        if case .text(let text) = node?.component, case .value(let value) = text.content { value } else { nil }
    }
}

/// The notch draws the trees the state frame names (spec §9.1, §9.5): the compact owner's compact
/// slots, the page's expanded slot, never inferred from the phase.
@MainActor @Test func theNotchDrawsTheTreesItsStateFrameNames() {
    let (panels, host, _) = panels()
    let compact = CGRect(x: 573, y: 0, width: 366, height: 32)
    panels.present(render("a", seq: 1, "\"compactLeading\":\(text("L")),\"compactTrailing\":\(text("T")),\"expanded\":\(text("A"))"))
    panels.present(render("b", seq: 2, "\"expanded\":\(text("B"))"))
    #expect(host.fills.isEmpty, "no state frame names a plugin yet")
    panels.present(state("B", seq: 3, frame: compact, visible: #"{"compact":"a","page":null}"#))
    panels.present(state("B", "expanded", seq: 4, frame: compact, visible: #"{"compact":null,"page":"b"}"#))
    panels.present(state("B", "hidden", seq: 5, frame: compact))
    #expect(host.fills.map(\.0) == ["B", "B", "B"])
    #expect(host.fills.map { texts($0.1) } == [["L", "T", nil], [nil, nil, "B"], [nil, nil, nil]])
}

/// The open panel draws a dot per page (spec §9.2); a single page, or a notch at rest, none.
@MainActor @Test func theOpenPanelDrawsPageDotsForTwoOrMorePages() {
    let (panels, host, _) = panels()
    let open = CGRect(x: 516, y: 0, width: 480, height: 200)
    panels.present(state("B", "expanded", seq: 1, frame: open, visible: #"{"compact":null,"page":"b","pages":["a","b"]}"#))
    panels.present(state("B", "expanded", seq: 2, frame: open, visible: #"{"compact":null,"page":"b","pages":["b"]}"#))
    panels.present(state("B", "expanded", seq: 3, frame: open, visible: #"{"compact":null,"page":"a","pages":["a","b"]}"#))
    #expect(host.fills.map(\.1.pageDots) == [PageDots(pages: ["a", "b"], page: "b"), nil, PageDots(pages: ["a", "b"], page: "a")])
    #expect(host.fills.first?.1.pageDots?.current == 1)
}

@MainActor @Test func aRenderFrameRedrawsOnlyTheNotchesShowingItsTrees() {
    let (panels, host, _) = panels()
    panels.present(state("B", seq: 1, frame: CGRect(x: 573, y: 0, width: 366, height: 32), visible: #"{"compact":"a","page":null}"#))
    panels.present(state("E", seq: 2, frame: CGRect(x: 2372, y: -98, width: 200, height: 32)))
    panels.present(render("a", seq: 3, "\"compactLeading\":\(text("1"))"))
    panels.present(render("b", seq: 4, "\"compactLeading\":\(text("other"))"))
    panels.present(render("a", seq: 5, "\"compactTrailing\":\(text("2"))"))
    panels.present(render("a", seq: 6, "\"compactLeading\":null"))
    #expect(host.fills.map(\.0) == ["B", "B", "B"], "only changes are drawn")
    #expect(
        host.fills.map { texts($0.1) } == [["1", nil, nil], ["1", "2", nil], [nil, "2", nil]], "a left-out slot is kept, null empties it")
}

@MainActor @Test func aStateFrameWithoutVisiblePluginsShowsNone() {
    let (panels, host, _) = panels()
    panels.present(render("a", seq: 1, "\"compactLeading\":\(text("L"))"))
    panels.present(
        Frame(
            state: #"{"seq":2,"display":"B","state":{"type":"idle"},"frame":{"x":0,"y":0,"width":200,"height":32},"#
                + #""animation":{"type":"none"},"appearance":{"cornerRadius":{"compact":{"top":0,"bottom":14},"expanded":{"top":0,"bottom":32}}}}"#
        )!)
    #expect(host.fills.isEmpty)
}

/// Controls' events carry their plugin's latest revision (spec §10.3), and the same tree in a newer
/// frame redraws, so a control reconciles with it (§10.5) even when only another slot changed.
@MainActor @Test func eachSlotCarriesTheRevisionOfItsTreesFrame() {
    let (panels, host, _) = panels()
    panels.present(render("a", seq: 1, "\"compactLeading\":\(text("L")),\"expanded\":\(text("A"))"))
    panels.present(render("a", seq: 2, "\"compactTrailing\":\(text("T"))"))
    panels.present(render("b", seq: 3, "\"expanded\":\(text("B"))"))
    panels.present(
        state("B", "expanded", seq: 4, frame: CGRect(x: 573, y: 0, width: 366, height: 32), visible: #"{"compact":"a","page":"b"}"#))
    #expect(
        host.fills.last?.1.revisions == [.compactLeading: 2, .compactTrailing: 2, .expanded: 3],
        "one revision per plugin, its latest, on all its slots, as the simulator stamps it")
    panels.present(render("b", seq: 5, "\"expanded\":\(text("B"))"))
    #expect(host.fills.count == 2, "the same tree in a newer frame is drawn again")
    #expect(host.fills.last?.1.revisions[.expanded] == 5)
}

/// Each slot names the plugin it draws, whose images its `Image`s show (spec §10.5).
@MainActor @Test func eachSlotNamesThePluginItsTreeCameFrom() {
    let (panels, host, _) = panels()
    panels.present(render("a", seq: 1, "\"compactLeading\":\(text("L"))"))
    panels.present(render("b", seq: 2, "\"expanded\":\(text("B"))"))
    panels.present(
        state("B", "expanded", seq: 3, frame: CGRect(x: 573, y: 0, width: 366, height: 32), visible: #"{"compact":"a","page":"b"}"#))
    #expect(
        host.fills.last?.1.owners == [.compactLeading: SlotOwner(plugin: "a", run: 0), .expanded: SlotOwner(plugin: "b", run: 0)],
        "a slot with no tree names none")
}

/// Every render frame marks its images shown, as the core's cache does when it loads them, so the
/// host evicts what the core evicts.
@MainActor @Test func aRenderFrameMarksItsImagesShown() {
    let images = ImageStore(budget: 8)
    let pixel = ImageStore.pixels(width: 1, height: 1, rgba: Data([0, 0, 0, 0]))!
    images.put(pixel, plugin: "a", src: "x")
    images.put(pixel, plugin: "a", src: "y")
    let (panels, _, _) = panels(images: images)
    panels.present(render("a", seq: 1, #""expanded":{"type":"Image","props":{"src":"x"}},"compactLeading":null"#))
    images.put(pixel, plugin: "a", src: "z")
    #expect(images.image(plugin: "a", src: "x") != nil)
    #expect(images.image(plugin: "a", src: "y") == nil)
}

/// A plugin's revisions only grow within a run; one not above the last is a new run (a reload, a
/// restart): its trees replace the old run's and its slots are drawn afresh (controls lose the old run's
/// state). Images stay: the core forgets them on unload, and a new run's image may already be here.
@MainActor @Test func aRevisionNotAboveTheLastStartsANewRun() {
    let images = ImageStore()
    images.put(ImageStore.pixels(width: 1, height: 1, rgba: Data([0, 0, 0, 0]))!, plugin: "a", src: "x")
    let (panels, host, _) = panels(images: images)
    panels.present(
        state("B", "expanded", seq: 1, frame: CGRect(x: 573, y: 0, width: 366, height: 32), visible: #"{"compact":"a","page":"a"}"#))
    panels.present(render("a", seq: 2, "\"compactLeading\":\(text("L")),\"expanded\":\(text("A"))"))
    #expect(host.fills.last?.1.owners[.expanded] == SlotOwner(plugin: "a", run: 0))
    panels.present(Frame(render: #"{"seq":3,"plugin":"a","revision":1,"slots":{"expanded":\#(text("A"))}}"#)!)
    #expect(texts(host.fills.last!.1) == [nil, nil, "A"], "the old run's compact tree is gone")
    #expect(host.fills.last?.1.owners == [.expanded: SlotOwner(plugin: "a", run: 1)])
    #expect(host.fills.last?.1.revisions[.expanded] == 1)
    #expect(images.image(plugin: "a", src: "x") != nil, "a new run's image sent before its frame stays")
}

/// The compact slots sit beside the display's own notch, not one inferred from the shape.
@MainActor @Test func theCompactSlotsAreBesideTheReportedNotch() {
    let (panels, host, _) = panels()
    panels.present(state("B", seq: 1, frame: CGRect(x: 533, y: 0, width: 446, height: 32)))
    #expect(host.looks.last?.compactSlots.leading == CGRect(x: 12, y: 0, width: 108, height: 32))
    #expect(host.looks.last?.compactSlots.trailing == CGRect(x: 326, y: 0, width: 108, height: 32))
}

/// Each alert is announced to VoiceOver (spec §9.4 item 7, §19): what its page reads, once.
@MainActor @Test func anAlertIsAnnouncedOnceWithWhatItsPageReads() {
    let (panels, host, _) = panels()
    let open = CGRect(x: 516, y: 0, width: 480, height: 200)
    let alert = #"{"compact":null,"page":"a"}"#
    panels.present(render("a", seq: 1, "\"expanded\":\(text("Break over"))"))
    panels.present(state("B", "expanding", seq: 2, frame: open, visible: alert, openedBy: "alert"))
    panels.present(state("E", "expanding", seq: 3, frame: open, visible: alert, openedBy: "alert"))
    panels.present(state("B", "expanded", seq: 4, frame: open, visible: alert, openedBy: "alert"))
    panels.present(render("a", seq: 5, "\"expanded\":\(text("Break over!"))"))
    #expect(host.announcements == ["Break over"], "once, on every display, for as long as it shows")
}

/// The page mounts as the alert opens (spec §9.5), so its tree can come after the state frame.
@MainActor @Test func anAlertWhosePageHasNotDrawnYetIsAnnouncedWhenItDoes() {
    let (panels, host, _) = panels()
    let open = CGRect(x: 516, y: 0, width: 480, height: 200)
    panels.present(state("B", "expanding", seq: 1, frame: open, visible: #"{"compact":null,"page":"a"}"#, openedBy: "alert"))
    panels.present(render("a", seq: 2, "\"compactLeading\":\(text("12m"))"))
    panels.present(render("a", seq: 3, "\"expanded\":{\"type\":\"VStack\",\"props\":{},\"children\":[]}"))
    #expect(host.announcements.isEmpty, "nothing to read yet")
    panels.present(render("a", seq: 4, "\"expanded\":\(text("Done"))"))
    #expect(host.announcements == ["Done"])
}

/// An alert queued while the user's panel was open is announced when it shows; hovering an alert
/// makes it the user's panel, which isn't announced again; the next alert is.
@MainActor @Test func onlyAlertsAreAnnouncedEachWhenItShows() {
    let (panels, host, _) = panels()
    let open = CGRect(x: 516, y: 0, width: 480, height: 200)
    let rest = CGRect(x: 653, y: 0, width: 206, height: 32)
    panels.present(render("a", seq: 1, "\"expanded\":\(text("A"))"))
    panels.present(render("b", seq: 2, "\"expanded\":\(text("B"))"))
    panels.present(state("B", "expanded", seq: 3, frame: open, visible: #"{"compact":null,"page":"a"}"#, openedBy: "user"))
    #expect(host.announcements.isEmpty, "the user opened it")
    panels.present(state("B", "collapsing", seq: 4, frame: rest))
    panels.present(state("B", "expanding", seq: 5, frame: open, visible: #"{"compact":null,"page":"b"}"#, openedBy: "alert"))
    panels.present(state("B", "expanded", seq: 6, frame: open, visible: #"{"compact":null,"page":"b"}"#, openedBy: "user"))
    panels.present(state("B", "collapsing", seq: 7, frame: rest))
    panels.present(state("B", "expanding", seq: 8, frame: open, visible: #"{"compact":null,"page":"b"}"#, openedBy: "alert"))
    panels.present(state("B", "expanding", seq: 9, frame: open, visible: #"{"compact":null,"page":"a"}"#, openedBy: "alert"))
    #expect(host.announcements == ["B", "B", "A"])
}
