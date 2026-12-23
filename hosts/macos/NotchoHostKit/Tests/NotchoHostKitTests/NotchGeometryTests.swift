import CoreGraphics
import Testing

@testable import NotchoHostKit

/// What `NSScreen` reports for a display, in points: its size, `safeAreaInsets.top` and the
/// widths of `auxiliaryTopLeftArea` and `auxiliaryTopRightArea`.
private struct Fixture: Sendable, CustomTestStringConvertible {
    let name: String
    let size: CGSize
    let top: CGFloat
    let left: CGFloat
    let right: CGFloat
    let notch: CGRect

    var testDescription: String { name }

    func measured() -> CGRect? {
        NotchGeometry.notch(
            screenSize: size,
            safeAreaTop: top,
            auxiliaryTopLeft: CGRect(x: 0, y: size.height - top, width: left, height: top),
            auxiliaryTopRight: CGRect(x: size.width - right, y: size.height - top, width: right, height: top)
        )
    }
}

/// Every notched MacBook at its default scaling, and the 14" at "More Space".
// shortcut: the notch widths are representative, not measured on each model; T-1406 (NOT-132)
// checks the alignment on real 14" and 16" MacBook Pros and should replace them with what it reads.
private let models = [
    Fixture(
        name: "MacBook Pro 14\"", size: CGSize(width: 1512, height: 982), top: 32, left: 653, right: 653,
        notch: CGRect(x: 653, y: 0, width: 206, height: 32)),
    Fixture(
        name: "MacBook Pro 16\"", size: CGSize(width: 1728, height: 1117), top: 32, left: 761, right: 761,
        notch: CGRect(x: 761, y: 0, width: 206, height: 32)),
    Fixture(
        name: "MacBook Air 13\"", size: CGSize(width: 1470, height: 956), top: 32, left: 638, right: 638,
        notch: CGRect(x: 638, y: 0, width: 194, height: 32)),
    Fixture(
        name: "MacBook Air 15\"", size: CGSize(width: 1710, height: 1112), top: 32, left: 758, right: 758,
        notch: CGRect(x: 758, y: 0, width: 194, height: 32)),
    Fixture(
        name: "MacBook Pro 14\" at More Space", size: CGSize(width: 1800, height: 1169), top: 38, left: 777.5,
        right: 777.5, notch: CGRect(x: 777.5, y: 0, width: 245, height: 38)),
]

@Test(arguments: models)
private func theNotchComesFromTheInsetAndTheAreasBesideIt(model: Fixture) {
    #expect(model.measured() == model.notch)
}

@Test func asymmetricAreasPlaceTheNotchOffCentre() {
    let notch = NotchGeometry.notch(
        screenSize: CGSize(width: 1512, height: 982), safeAreaTop: 32,
        auxiliaryTopLeft: CGRect(x: 0, y: 950, width: 600, height: 32),
        auxiliaryTopRight: CGRect(x: 812, y: 950, width: 700, height: 32))
    #expect(notch == CGRect(x: 600, y: 0, width: 212, height: 32))
}

@Test func aDisplayWithZeroInsetsHasNoNotch() {
    let area = CGRect(x: 0, y: 950, width: 653, height: 32)
    #expect(
        NotchGeometry.notch(
            screenSize: CGSize(width: 3008, height: 1692), safeAreaTop: 0, auxiliaryTopLeft: nil, auxiliaryTopRight: nil)
            == nil)
    #expect(
        NotchGeometry.notch(
            screenSize: CGSize(width: 1512, height: 982), safeAreaTop: 0, auxiliaryTopLeft: area, auxiliaryTopRight: area)
            == nil)
}

@Test func anInsetWithoutBothAreasHasNoNotch() {
    let area = CGRect(x: 0, y: 950, width: 653, height: 32)
    let size = CGSize(width: 1512, height: 982)
    #expect(NotchGeometry.notch(screenSize: size, safeAreaTop: 32, auxiliaryTopLeft: nil, auxiliaryTopRight: area) == nil)
    #expect(NotchGeometry.notch(screenSize: size, safeAreaTop: 32, auxiliaryTopLeft: area, auxiliaryTopRight: nil) == nil)
}

@Test func anInsetAsTallAsTheDisplayIsStillANotch() {
    let notch = NotchGeometry.notch(
        screenSize: CGSize(width: 1512, height: 982), safeAreaTop: 982,
        auxiliaryTopLeft: CGRect(x: 0, y: 0, width: 653, height: 982),
        auxiliaryTopRight: CGRect(x: 859, y: 0, width: 653, height: 982))
    #expect(notch == CGRect(x: 653, y: 0, width: 206, height: 982))
}

/// Values the core would refuse (spec §6.1: a notch inside the display, finite, not empty) give
/// the island instead.
@Test(arguments: [
    (CGFloat(32), CGFloat(756), CGFloat(756)),  // the areas cover the whole top edge
    (CGFloat(32), CGFloat(800), CGFloat(800)),  // they overlap
    (CGFloat(1000), CGFloat(653), CGFloat(653)),  // the inset is taller than the display
    (CGFloat.nan, CGFloat(653), CGFloat(653)),
    (CGFloat.infinity, CGFloat(653), CGFloat(653)),
    (CGFloat(32), CGFloat.nan, CGFloat(653)),
    (CGFloat(32), CGFloat(653), -CGFloat.infinity),
])
func impossibleValuesHaveNoNotch(top: CGFloat, left: CGFloat, right: CGFloat) {
    let notch = NotchGeometry.notch(
        screenSize: CGSize(width: 1512, height: 982), safeAreaTop: top,
        auxiliaryTopLeft: CGRect(x: 0, y: 0, width: left, height: 32),
        auxiliaryTopRight: CGRect(x: 0, y: 0, width: right, height: 32))
    #expect(notch == nil)
}
