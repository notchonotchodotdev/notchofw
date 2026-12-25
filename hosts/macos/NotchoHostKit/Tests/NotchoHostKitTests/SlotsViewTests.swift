import AppKit
import NotchoViews
import SwiftUI
import Testing

@testable import NotchoHostKit

/// The notch's panel is non-activating, so it is often not key while open; `SlotsView` still draws
/// its controls active, so a primary button keeps its tint (spec §15.5).
@MainActor
@Test func slotsDrawTintedControlsInAWindowThatIsNotKey() throws {
    let frame = RenderFrame(
        json:
            ##"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":{"type":"Button","props":{"label":"Go","variant":"primary","color":"#FF0000"},"handlers":{"onPress":"1.1"}}}}"##,
        icons: generatedIcons)
    let button = try #require(frame?.slots[.expanded] ?? nil)
    let panel = CGRect(x: 0, y: 0, width: 200, height: 80)
    let look = NotchLook(
        shape: NotchShape(frame: panel, top: 0, bottom: 0), background: .named("black"), border: nil, shadow: nil, motion: .jump,
        compactSlots: CompactSlots(shape: panel, notch: nil))
    // As the snapshot tests draw: label colours read these once per process, so drawing first with
    // the system's own would change their pixels.
    UserDefaults.standard.setVolatileDomain(["increaseContrast": false, "reduceTransparency": false], forName: UserDefaults.argumentDomain)
    let view = NSHostingView(rootView: SlotsView(content: PanelContent(expanded: button), look: look).background(.black))
    view.appearance = NSAppearance(named: .darkAqua)
    // Borderless, so never key, as the panel is until clicked.
    let window = NSWindow(contentRect: panel, styleMask: .borderless, backing: .buffered, defer: false)
    window.contentView = view
    view.layoutSubtreeIfNeeded()
    #expect(!window.isKeyWindow)
    let pixels = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
    view.cacheDisplay(in: view.bounds, to: pixels)
    let red = (0..<pixels.pixelsWide).contains { x in
        (0..<pixels.pixelsHigh).contains { y in
            guard let color = pixels.colorAt(x: x, y: y) else { return false }
            // Red well above green and blue; the inactive grey has them about equal.
            return color.redComponent - max(color.greenComponent, color.blueComponent) > 0.5
        }
    }
    #expect(red, "the primary button is drawn in its tint, not the inactive grey")
}
