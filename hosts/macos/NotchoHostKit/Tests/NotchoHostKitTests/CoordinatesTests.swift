import CoreGraphics
import Testing

@testable import NotchoHostKit

/// A 14" MacBook Pro as the primary display: AppKit's global origin is its bottom-left corner.
private let primary = CGRect(x: 0, y: 0, width: 1512, height: 982)
private let primaryHeight = primary.height

@Test func thePrimaryDisplayKeepsItsFrame() {
    #expect(Coordinates.global(primary, primaryHeight: primaryHeight) == primary)
}

@Test(arguments: [
    // Above the primary: AppKit y grows up, the core's grows down.
    (CGRect(x: 0, y: 982, width: 1920, height: 1080), CGRect(x: 0, y: -1080, width: 1920, height: 1080)),
    // Below it, offset right.
    (CGRect(x: 200, y: -1080, width: 1920, height: 1080), CGRect(x: 200, y: 982, width: 1920, height: 1080)),
    // Left of it, bottoms aligned.
    (CGRect(x: -1920, y: 0, width: 1920, height: 1080), CGRect(x: -1920, y: -98, width: 1920, height: 1080)),
])
func otherDisplaysMoveIntoTheTopLeftGlobalSpace(appKit: CGRect, global: CGRect) {
    #expect(Coordinates.global(appKit, primaryHeight: primaryHeight) == global)
}

@Test(arguments: [
    // The pointer 10 pt below the primary's top edge.
    (CGPoint(x: 700, y: 972), primary, CGPoint(x: 700, y: 10)),
    // On a display above the primary.
    (CGPoint(x: 100, y: 2057), CGRect(x: 0, y: 982, width: 1920, height: 1080), CGPoint(x: 100, y: 5)),
    // On a display below it.
    (CGPoint(x: 300, y: -1), CGRect(x: 200, y: -1080, width: 1920, height: 1080), CGPoint(x: 100, y: 1)),
    // On a display left of it.
    (CGPoint(x: -1900, y: 1060), CGRect(x: -1920, y: 0, width: 1920, height: 1080), CGPoint(x: 20, y: 20)),
    // The top-left corner itself.
    (CGPoint(x: 0, y: 982), primary, CGPoint(x: 0, y: 0)),
])
func aPointerLocationBecomesDisplayLocal(appKit: CGPoint, screen: CGRect, local: CGPoint) {
    #expect(Coordinates.local(appKit, in: screen) == local)
}

@Test func aDisplayLocalFrameBecomesAnAppKitWindowFrame() {
    let notch = CGRect(x: 653, y: 0, width: 206, height: 32)
    #expect(Coordinates.appKit(notch, in: primary) == CGRect(x: 653, y: 950, width: 206, height: 32))
    let above = CGRect(x: -1920, y: 982, width: 1920, height: 1080)
    #expect(Coordinates.appKit(notch, in: above) == CGRect(x: -1267, y: 2030, width: 206, height: 32))
}

/// Points are points whatever the scale factor: a 1x external display beside a 2x built-in one
/// converts by its point frame alone, and fractional points come through exactly, unrounded.
@Test(arguments: [
    CGRect(x: 0, y: 0, width: 1496.5, height: 967.5),
    CGRect(x: 1512, y: -98, width: 2560, height: 1440),
    CGRect(x: -1280.25, y: 982, width: 1280.25, height: 800.75),
])
func conversionsRoundTripExactlyOnAnyDisplay(screen: CGRect) {
    let local = CGRect(x: 10.25, y: 0.5, width: 206.75, height: 37.125)
    let window = Coordinates.appKit(local, in: screen)
    #expect(Coordinates.local(CGPoint(x: window.minX, y: window.maxY), in: screen) == local.origin)
    let global = Coordinates.global(screen, primaryHeight: 967.5)
    #expect(Coordinates.global(global, primaryHeight: 967.5) == screen, "flipping twice is the identity")
}
