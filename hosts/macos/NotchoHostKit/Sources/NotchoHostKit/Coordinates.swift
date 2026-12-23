import CoreGraphics

/// Converts between AppKit's global space (origin at the primary display's bottom-left corner,
/// y up) and the core's (spec §6.1): display bounds in a shared top-left global space, everything
/// else display-local with the origin at the display's top-left corner, y down. All in points, so
/// scale factors don't enter, and nothing is rounded.
public enum Coordinates {
    /// A rect in AppKit's global space, such as a screen's frame, in the core's top-left global
    /// space. `primaryHeight` is the height of the display whose frame starts at the origin.
    /// Flipping is its own inverse, so this also takes a global rect back to AppKit's.
    public static func global(_ rect: CGRect, primaryHeight: CGFloat) -> CGRect {
        CGRect(x: rect.minX, y: primaryHeight - rect.maxY, width: rect.width, height: rect.height)
    }

    /// A point in AppKit's global space, such as the pointer's, local to the display whose AppKit
    /// frame is `screen`.
    public static func local(_ point: CGPoint, in screen: CGRect) -> CGPoint {
        CGPoint(x: point.x - screen.minX, y: screen.maxY - point.y)
    }

    /// A display-local rect, such as a notch frame, in AppKit's global space: a window frame.
    public static func appKit(_ rect: CGRect, in screen: CGRect) -> CGRect {
        CGRect(x: screen.minX + rect.minX, y: screen.maxY - rect.maxY, width: rect.width, height: rect.height)
    }
}
