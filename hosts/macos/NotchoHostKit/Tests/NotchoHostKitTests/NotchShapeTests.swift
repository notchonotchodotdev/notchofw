import CoreGraphics
import Testing

@testable import NotchoHostKit

/// A compact notch with a 14 pt bottom radius and 8 pt concave ears at the top.
private let compact = NotchShape(frame: CGRect(x: 600, y: 0, width: 300, height: 32), top: 8, bottom: 14)

@Test(arguments: [
    (CGPoint(x: 750, y: 16), true),  // the middle
    (CGPoint(x: 600, y: 0), true),  // the top-left corner: half-open, so in
    (CGPoint(x: 600, y: 16), true),  // on the left edge
    (CGPoint(x: 900, y: 16), false),  // on the right edge: out, as Rect.contains (spec §6.1)
    (CGPoint(x: 750, y: 32), false),  // on the bottom edge
    (CGPoint(x: 899.75, y: 16), true),  // just inside, fractional
    (CGPoint(x: 599.75, y: 16), false),  // just outside, beside the ear
])
func pointsOnAndNearTheEdges(point: CGPoint, inside: Bool) {
    #expect(compact.contains(point) == inside)
}

@Test(arguments: [
    (CGPoint(x: 601, y: 31), false),  // the bottom-left corner, cut away by the radius
    (CGPoint(x: 899, y: 31), false),  // the bottom-right one
    (CGPoint(x: 605, y: 27), true),  // inside the bottom-left arc
    (CGPoint(x: 614, y: 32 - 14 - 0.5), true),  // above where the arc starts
    (CGPoint(x: 750, y: 31), true),  // the bottom edge's straight part, between the arcs
    (CGPoint(x: 600, y: 18), true),  // exactly on the arc: in
    (CGPoint(x: 895, y: 27), true),  // inside the bottom-right arc
])
func theBottomCornersAreRounded(point: CGPoint, inside: Bool) {
    #expect(compact.contains(point) == inside)
}

@Test(arguments: [
    (CGPoint(x: 599, y: 0.5), true),  // the ear joins the screen edge
    (CGPoint(x: 592, y: 0), true),  // exactly on the ear's arc, where it meets the screen edge: in
    (CGPoint(x: 901, y: 0.5), true),  // the right ear, by the body
    (CGPoint(x: 593, y: 7), false),  // the concave cut-out under the left ear
    (CGPoint(x: 906, y: 7), false),  // under the right ear
    (CGPoint(x: 907, y: 0.5), false),  // the right ear's thin outer tip, under its curve
    (CGPoint(x: 900, y: 0.5), true),  // the right ear starts where the body's half-open edge stops
    (CGPoint(x: 908, y: 0), false),  // and ends half-open too
    (CGPoint(x: 591.9, y: 0), false),  // beyond the ear
    (CGPoint(x: 599, y: 8), false),  // below the ear, beside the body
])
func theTopCornersAreConcaveEars(point: CGPoint, inside: Bool) {
    #expect(compact.contains(point) == inside)
}

/// Radius 10 puts whole points exactly on the arcs (6-8-10 triangles): the arcs are in.
@Test(arguments: [CGPoint(x: 4, y: 38), CGPoint(x: 96, y: 38), CGPoint(x: -4, y: 2), CGPoint(x: 104, y: 2)])
func pointsExactlyOnAnArcAreIn(point: CGPoint) {
    #expect(NotchShape(frame: CGRect(x: 0, y: 0, width: 100, height: 40), top: 10, bottom: 10).contains(point))
}

@Test func withoutRadiiItIsTheFrame() {
    let plain = NotchShape(frame: CGRect(x: 0, y: 0, width: 10, height: 10), top: 0, bottom: 0)
    #expect(plain.contains(CGPoint(x: 0, y: 9.99)))
    #expect(plain.contains(CGPoint(x: 9.99, y: 9.99)))
    #expect(!plain.contains(CGPoint(x: -0.01, y: 0)))
}

/// Radii the drawing could not honour are clamped the same way for hit testing.
@Test func radiiAreClampedToTheFrame() {
    let pill = NotchShape(frame: CGRect(x: 0, y: 0, width: 20, height: 100), top: -5, bottom: 500)
    #expect(pill.top == 0)
    #expect(pill.bottom == 10)
    let flat = NotchShape(frame: CGRect(x: 0, y: 0, width: 100, height: 4), top: 50, bottom: 50)
    #expect(flat.top == 4)
    #expect(flat.bottom == 0, "the ears' curves take the whole height")
    let shared = NotchShape(frame: CGRect(x: 0, y: 0, width: 100, height: 32), top: 20, bottom: 14)
    #expect(shared.bottom == 12, "the bottom corners get what the ears leave of the sides")
}

/// The outline the panel fills: the body with its rounded bottom, and an ear outside each top
/// corner reaching to the screen edge.
@Test func theOutlineSpansTheBodyAndItsEars() {
    let shape = NotchShape(frame: CGRect(x: 100, y: 0, width: 200, height: 40), top: 10, bottom: 14)
    #expect(roughly(shape.outline.boundingBoxOfPath, CGRect(x: 90, y: 0, width: 220, height: 40)))
}

/// The outline and hit testing agree away from the arcs (the drawn arcs are Bézier curves).
@Test(arguments: [
    (CGPoint(x: 200, y: 20), true),  // the body
    (CGPoint(x: 99, y: 0.5), true),  // the left ear, at the screen edge
    (CGPoint(x: 301, y: 0.5), true),  // the right ear
    (CGPoint(x: 95, y: 8), false),  // cut out of the left ear
    (CGPoint(x: 305, y: 8), false),  // cut out of the right ear
    (CGPoint(x: 101, y: 39), false),  // the rounded-off bottom-left corner
    (CGPoint(x: 299, y: 39), false),  // the rounded-off bottom-right corner
    (CGPoint(x: 200, y: 39.5), true),  // the bottom edge between the corners
])
func theOutlineMatchesHitTesting(point: CGPoint, inside: Bool) {
    let shape = NotchShape(frame: CGRect(x: 100, y: 0, width: 200, height: 40), top: 10, bottom: 14)
    #expect(shape.outline.contains(point) == inside)
    #expect(shape.contains(point) == inside)
}

@Test func withoutRadiiTheOutlineIsTheFrame() {
    let plain = NotchShape(frame: CGRect(x: 10, y: 0, width: 50, height: 30), top: 0, bottom: 0)
    #expect(roughly(plain.outline.boundingBoxOfPath, plain.frame))
    #expect(plain.outline.contains(CGPoint(x: 10.5, y: 29.5)))
}

/// Equal but for the arcs' rounding errors.
func roughly(_ a: CGRect, _ b: CGRect) -> Bool {
    [a.minX - b.minX, a.minY - b.minY, a.width - b.width, a.height - b.height].allSatisfy { abs($0) < 1e-9 }
}
