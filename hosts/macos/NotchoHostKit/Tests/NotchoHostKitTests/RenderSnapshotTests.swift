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

/// The macOS whose references apply, as `macos-27.2` (`macos-27-2-` in the file names).
private let macOS: String = {
    let version = ProcessInfo.processInfo.operatingSystemVersion
    return "macos-\(version.majorVersion).\(version.minorVersion)"
}()

/// `node` drawn the same on every machine: at 1×, in a fixed box per slot (the expanded slot's as
/// in a 368 pt panel, the compact slots' as beside a 200 pt notch), on the notch's black, in the
/// dark appearance and without Increase Contrast or Reduce Transparency whatever the system's, with
/// English text, UTC and a fixed time.
@MainActor private func draw(_ node: RenderNode, slot: String, locale: String?) -> NSImage {
    // Controls and label colours follow the user's Increase Contrast and Reduce Transparency, not
    // the appearance; the argument domain turns both off for this process only.
    UserDefaults.standard.setVolatileDomain(["increaseContrast": false, "reduceTransparency": false], forName: UserDefaults.argumentDomain)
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
    view.appearance = NSAppearance(named: NSAppearance.Name(PanelAppearance.dark.rawValue))
    // In a window, so the AppKit-backed controls draw.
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
