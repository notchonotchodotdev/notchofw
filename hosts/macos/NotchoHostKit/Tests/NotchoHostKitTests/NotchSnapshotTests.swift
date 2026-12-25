import AppKit
import NotchoViews
import SnapshotTesting
import SwiftUI
import Testing

@testable import NotchoHostKit

/// The notch as the app's panels draw it (`NotchDrawing`: the shape's fill, border and shadow, and
/// `SlotsView`'s slots in it), against the PNGs in `__Snapshots__`, one set per macOS minor version
/// as `RenderSnapshotTests`' (spec §17). Each case is a state frame on a 440 × 200 pt display whose
/// notch, when it has one, is 100 pt wide at its top centre, drawn on a grey wallpaper so the black
/// shape shows. Increase Contrast isn't drawn: controls and label colours read it from the system
/// once per process, so it is checked by hand (docs/parity.md). Re-record as `RenderSnapshotTests`.
@MainActor
@Suite(.snapshots(record: ProcessInfo.processInfo.environment["SNAPSHOT_TESTING_RECORD"].flatMap { .init(rawValue: $0) } ?? .never))
struct NotchSnapshotTests {
    struct Case: Sendable, CustomStringConvertible {
        let name: String
        let phase: String
        let frame: CGRect
        var notch = true
        var appearance = ""
        var slots: String
        var pages: [String] = []
        var page: String?
        var rightToLeft = false

        var description: String { name }
    }

    nonisolated static let display = CGSize(width: 440, height: 200)
    nonisolated static let notch = CGRect(x: 170, y: 0, width: 100, height: 32)

    nonisolated static let cases: [Case] = [
        // The compact slots beside the notch, each 12 pt in from the shape's outer edge.
        Case(
            name: "compact-beside-the-notch", phase: "idle", frame: CGRect(x: 110, y: 0, width: 220, height: 32),
            slots: #""compactLeading":\#(text("9:41")),"compactTrailing":\#(icon("timer"))"#),
        // No notch: the island, 200 × 32 pt at the shape's centre, with the same slots.
        Case(
            name: "compact-beside-the-island", phase: "idle", frame: CGRect(x: 50, y: 0, width: 340, height: 32), notch: false,
            slots: #""compactLeading":\#(text("9:41")),"compactTrailing":\#(text("25:00"))"#),
        // Peek grows the compact shape 4 pt left, right and down.
        Case(
            name: "peek", phase: "peek", frame: CGRect(x: 106, y: 0, width: 228, height: 36),
            slots: #""compactLeading":\#(text("9:41")),"compactTrailing":\#(icon("timer"))"#),
        // A compact tree wider than its slot is cut at the notch.
        Case(
            name: "compact-clipped", phase: "idle", frame: CGRect(x: 110, y: 0, width: 220, height: 32),
            slots:
                #""compactLeading":{"type":"Stack","props":{"direction":"row","width":140},"children":[\#(text("A compact label too wide"))]}"#
        ),
        // The expanded panel: its radii, border and shadow, the tree inset 16 × 24 pt, page dots.
        Case(
            name: "expanded", phase: "expanded", frame: CGRect(x: 40, y: 0, width: 360, height: 150),
            appearance: ##","border":{"width":1,"color":"#FFFFFF66"},"shadow":{"radius":12,"opacity":0.8}"##,
            slots: #""expanded":{"type":"Stack","props":{"spacing":4},"children":[\#(text("Focus")),\#(text("25:00 left"))]}"#,
            pages: ["a", "b", "c"], page: "b"),
        // The expanded tree in a right-to-left language: at the top right, its rows running right to left.
        Case(
            name: "expanded-right-to-left", phase: "expanded", frame: CGRect(x: 40, y: 0, width: 360, height: 150),
            slots: #""expanded":{"type":"Stack","props":{"direction":"row","spacing":8},"children":[\#(icon("timer")),\#(text("25:00"))]}"#,
            rightToLeft: true),
    ]

    @Test(arguments: cases)
    func notchDrawsAsRecorded(_ fixture: Case) throws {
        let state = try #require(StateFrame(json: json(fixture)))
        let notch = fixture.notch ? Self.notch : nil
        let look = try #require(state.look(on: CGRect(origin: .zero, size: Self.display), notch: notch))
        let render = try #require(
            RenderFrame(json: #"{"plugin":"p","revision":1,"slots":{\#(fixture.slots)}}"#, icons: generatedIcons))
        let content = PanelContent(
            compactLeading: render.slots[.compactLeading] ?? nil, compactTrailing: render.slots[.compactTrailing] ?? nil,
            expanded: render.slots[.expanded] ?? nil, pageDots: PageDots(pages: state.pages, page: state.pagePlugin))
        fixSystemLook()
        let english = Locale(identifier: "en_US_POSIX")
        let view = NSHostingView(
            rootView: NotchDrawing(look: look, content: content)
                .environment(\.contentDirection, fixture.rightToLeft ? .rightToLeft : .leftToRight)
                .environment(\.locale, english)
                .environment(\.textFormatter, TextFormatter(locale: english, timeZone: .gmt))
                .frame(width: Self.display.width, height: Self.display.height)
                .background(Color(white: 0.45)))
        assertSnapshot(
            of: image(of: view, size: Self.display), as: .image(precision: 0.995, perceptualPrecision: 0.98),
            named: "\(macOS).\(fixture.name)")
    }

    /// The state frame the core would send for `fixture`.
    private func json(_ fixture: Case) -> String {
        let value = fixture.phase == "expanded" ? #","value":{"openedBy":"user","focused":false}"# : ""
        let page = fixture.page.map { "\"\($0)\"" } ?? "null"
        let pages = fixture.pages.map { "\"\($0)\"" }.joined(separator: ",")
        let f = fixture.frame
        return """
            {"seq":1,"state":{"type":"\(fixture.phase)"\(value)},"display":"D",\
            "frame":{"x":\(f.minX),"y":\(f.minY),"width":\(f.width),"height":\(f.height)},"animation":{"type":"none"},\
            "appearance":{"cornerRadius":{"compact":{"top":6,"bottom":14},"expanded":{"top":8,"bottom":32}},\
            "background":"#000000"\(fixture.appearance)},\
            "visible":{"compact":null,"page":\(page),"pages":[\(pages)]}}
            """
    }
}

private func text(_ value: String) -> String { #"{"type":"Text","props":{"value":"\#(value)","lines":1}}"# }
private func icon(_ name: String) -> String { #"{"type":"Icon","props":{"name":"\#(name)"}}"# }
