import CoreGraphics

/// The notch as drawn (spec §15.5), display-local: `frame` is its body, the core's frame; the
/// bottom corners are rounded inside it, and the top corners are concave ears outside it that
/// join the screen edge. Drawing and hit testing share it, so they can't disagree (spec §9.1).
public struct NotchShape: Sendable, Equatable {
    public let frame: CGRect
    /// The ears' radius, at most the frame's height.
    public let top: CGFloat
    /// The bottom corners' radius, at most half the width and the whole height.
    public let bottom: CGFloat

    public init(frame: CGRect, top: CGFloat, bottom: CGFloat) {
        self.frame = frame
        self.top = min(max(top, 0), frame.height)
        self.bottom = min(max(bottom, 0), frame.width / 2, frame.height)
    }

    /// Half-open like the core's `Rect.contains` (spec §6.1): the left and top edges are in, the
    /// right and bottom edges out.
    public func contains(_ point: CGPoint) -> Bool {
        let (x, y) = (point.x, point.y)
        guard y >= frame.minY, y < frame.maxY else { return false }
        if x >= frame.minX, x < frame.maxX {
            guard y >= frame.maxY - bottom else { return true }
            let left = CGPoint(x: frame.minX + bottom, y: frame.maxY - bottom)
            let right = CGPoint(x: frame.maxX - bottom, y: frame.maxY - bottom)
            if x < left.x { return distance(point, left) <= bottom }
            if x > right.x { return distance(point, right) <= bottom }
            return true
        }
        // An ear fills the square beside the body's top corner outside the circle it is cut by.
        guard y < frame.minY + top else { return false }
        if x >= frame.minX - top, x < frame.minX {
            return distance(point, CGPoint(x: frame.minX - top, y: frame.minY + top)) >= top
        }
        if x >= frame.maxX, x < frame.maxX + top {
            return distance(point, CGPoint(x: frame.maxX + top, y: frame.minY + top)) >= top
        }
        return false
    }

    private func distance(_ a: CGPoint, _ b: CGPoint) -> CGFloat {
        hypot(a.x - b.x, a.y - b.y)
    }
}
