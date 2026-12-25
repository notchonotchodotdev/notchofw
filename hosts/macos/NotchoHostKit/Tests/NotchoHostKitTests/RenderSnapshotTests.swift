import AppKit
import NotchoViews
import SnapshotTesting
import SwiftUI
import Testing

@testable import NotchoHostKit

/// Every corpus tree as `NodeView` draws it in the notch's dark appearance, against the PNGs in
/// `__Snapshots__` (spec §17, renderer parity), one set per macOS minor version, since each draws
/// text, symbols and controls a little differently. The high-contrast appearance draws the same
/// pixels here (controls read Increase Contrast from the system, not the appearance), so it has
/// none. Re-record after a deliberate change with `SNAPSHOT_TESTING_RECORD=all bun run test` (or
/// `swift test` in this package) and review the diff; without it a missing or different image
/// fails, so CI never records (ADR 0015 says how to get the runner's set).
@MainActor
@Suite(.snapshots(record: ProcessInfo.processInfo.environment["SNAPSHOT_TESTING_RECORD"].flatMap { .init(rawValue: $0) } ?? .never))
struct RenderSnapshotTests {
    @Test(arguments: corpus.keys.sorted())
    func corpusTreeDrawsAsRecorded(name: String) throws {
        let fixture = try #require(corpus[name])
        let node = try #require(fixture.node)
        // Small text differs by a few anti-aliased pixels between GPUs; a layout change moves far more.
        assertSnapshot(
            of: draw(node, slot: fixture.slot, locale: fixture.locale), as: .image(precision: 0.995, perceptualPrecision: 0.98),
            named: "\(macOS).\(name)")
    }
}

/// Whether each corpus root fills the width of an offer wider than it needs (docs/parity.md):
/// `NodeView` measured 1000 pt wide, as the simulator's `data-fills` says. Only the width: the
/// AppKit-backed controls take any height offered when measured alone.
@MainActor @Test(arguments: corpus.keys.sorted())
func corpusRootFillsAsExpected(name: String) throws {
    let fixture = try #require(corpus[name])
    let node = try #require(fixture.node)
    fixSystemLook()
    let size = NSHostingController(rootView: NodeView(node: node)).sizeThatFits(in: CGSize(width: 1000, height: 120))
    #expect((size.width == 1000 ? "width" : nil) == fixture.expect.fills, "\(size)")
}

/// The colour of the pixel `x`, `y` points from the top left of `image`, drawn at 1×.
@MainActor private func pixel(_ image: NSImage, _ x: Int, _ y: Int) -> NSColor? {
    (image.representations.first as? NSBitmapImageRep)?.colorAt(x: x, y: y)
}

/// A tree of one node of `type` with `props` (JSON object members), drawn in the expanded slot.
@MainActor private func drawn(_ type: String, _ props: String) throws -> NSImage {
    let json = #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":{"type":"\#(type)","props":{\#(props)}}}}"#
    let node = try #require(RenderFrame(json: json, icons: generatedIcons)?.slots[.expanded] ?? nil)
    return draw(node, slot: "expanded", locale: nil)
}

/// Box style (spec §10.5) where a reference image would hide it: the corners SwiftUI clamps and clips.
@MainActor
struct BoxStyleDrawingTests {
    @Test func aRadiusAboveHalfTheSideDrawsACapsule() throws {
        let capsule = try drawn("Stack", #""width":40,"height":16,"background":"white","radius":8"#)
        let larger = try drawn("Stack", #""width":40,"height":16,"background":"white","radius":1000"#)
        #expect(capsule.tiffRepresentation == larger.tiffRepresentation)
    }

    @Test func aRoundedBackgroundClipsItsChildrenToItsCorners() throws {
        let image = try drawn("Overlay", #""align":"top","width":40,"height":40,"radius":20,"background":"blue""#)
        let square = try drawn("Overlay", #""align":"top","width":40,"height":40,"background":"blue""#)
        // The corner is outside the circle: the notch's black shows there, not the background.
        #expect(pixel(image, 1, 1)?.blueComponent ?? 1 < 0.1)
        #expect(pixel(square, 1, 1)?.blueComponent ?? 0 > 0.5)
    }

    @Test func opacityFadesTheComponent() throws {
        let faded = try drawn("Stack", #""width":10,"height":10,"background":"white","opacity":0.5"#)
        let level = try #require(pixel(faded, 5, 5)?.usingColorSpace(.deviceRGB)?.redComponent)
        #expect(abs(level - 0.5) < 0.05)
    }
}

/// `Text` with `lines` truncates only when its box is too narrow (spec §10.5, §10.6): where the row
/// has room it draws whole, as the simulator does, so the tree draws as it does with no line limit.
@MainActor
struct OneLineTextTests {
    @Test(arguments: corpus.filter { $0.value.tree.json.contains(#""lines":"#) }.keys.sorted())
    func aCorpusTreeDrawsItsOneLineTextWhole(name: String) throws {
        let fixture = try #require(corpus[name])
        try #expect(drawnWhole(fixture.tree.json, slot: fixture.slot, locale: fixture.locale))
    }

    /// A bounded box measures its row and draws it with the same offer, so the row keeps its widths.
    @Test func aRowInsideAMinimumWidthKeepsItsWidths() throws {
        let chip =
            #"{"type":"Stack","props":{"direction":"row","spacing":2,"align":"center","height":16,"padding":4},"children":[{"type":"Icon","props":{"name":"star","size":12}},{"type":"Text","props":{"value":"Tag","lines":1}}]}"#
        let filter = #"{"type":"Stack","props":{"padding":4},"children":[{"type":"Text","props":{"value":"Filter","lines":1}}]}"#
        let row = #"{"type":"Stack","props":{"direction":"row","spacing":8,"minWidth":10},"children":[\#(chip),\#(filter)]}"#
        try #expect(drawnWhole(row, slot: "expanded", locale: nil))
    }

    /// `tree` drawn the same as with its texts' line limits taken away.
    private func drawnWhole(_ tree: String, slot: String, locale: String?) throws -> Bool {
        let unlimited = tree.replacingOccurrences(of: #","lines":1"#, with: "").replacingOccurrences(of: #""lines":1,"#, with: "")
        let frame = { (tree: String) in #"{"plugin":"p","revision":1,"slots":{"\#(slot)":\#(tree)}}"# }
        let limited = try #require(RenderFrame(json: frame(tree), icons: generatedIcons)?.slots[Slot(rawValue: slot)!] ?? nil)
        let whole = try #require(RenderFrame(json: frame(unlimited), icons: generatedIcons)?.slots[Slot(rawValue: slot)!] ?? nil)
        #expect(limited != whole, "the tree has a line limit to take away")
        return draw(limited, slot: slot, locale: locale).tiffRepresentation == draw(whole, slot: slot, locale: locale).tiffRepresentation
    }
}

/// The macOS whose references apply, as `macos-27.2` (`macos-27-2-` in the file names).
let macOS: String = {
    let version = ProcessInfo.processInfo.operatingSystemVersion
    return "macos-\(version.majorVersion).\(version.minorVersion)"
}()

/// Controls and label colours follow the user's Increase Contrast and Reduce Transparency, not the
/// appearance, and read them once per process: the argument domain turns both off for this process
/// only, before anything draws.
@MainActor func fixSystemLook() {
    UserDefaults.standard.setVolatileDomain(["increaseContrast": false, "reduceTransparency": false], forName: UserDefaults.argumentDomain)
}

/// `node` drawn the same on every machine: at 1×, in a fixed box per slot (the expanded slot's as
/// in a 368 pt panel, the compact slots' as beside a 200 pt notch), on the notch's black, in the
/// dark appearance and without Increase Contrast or Reduce Transparency whatever the system's, with
/// English text, UTC and a fixed time.
@MainActor private func draw(_ node: RenderNode, slot: String, locale: String?) -> NSImage {
    fixSystemLook()
    let size = slot == "expanded" ? CGSize(width: 320, height: 120) : CGSize(width: 84, height: 32)
    let english = Locale(identifier: "en_US_POSIX")
    let view = NSHostingView(
        rootView: NodeView(node: node)
            .environment(\.layoutDirection, rightToLeft(language: locale) ? .rightToLeft : .leftToRight)
            .environment(\.locale, english)
            .environment(\.textFormatter, TextFormatter(locale: english, timeZone: .gmt))
            .environment(\.fixedNow, Date(timeIntervalSince1970: 45_296))
            .environment(\.controlActiveState, .key)
            .frame(width: size.width, height: size.height, alignment: .topLeading)
            .background(.black))
    return image(of: view, size: size)
}

/// `view` drawn at 1× in a `size` box, in the notch's dark appearance, in a window so the
/// AppKit-backed controls draw.
@MainActor func image(of view: NSView, size: CGSize) -> NSImage {
    view.appearance = NSAppearance(named: NSAppearance.Name(PanelAppearance.dark.rawValue))
    let window = NSWindow(contentRect: CGRect(origin: .zero, size: size), styleMask: .borderless, backing: .buffered, defer: false)
    window.contentView = view
    view.layoutSubtreeIfNeeded()
    let pixels = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: Int(size.width), pixelsHigh: Int(size.height), bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    pixels.size = size
    view.cacheDisplay(in: view.bounds, to: pixels)
    let image = NSImage(size: size)
    image.addRepresentation(pixels)
    return image
}
