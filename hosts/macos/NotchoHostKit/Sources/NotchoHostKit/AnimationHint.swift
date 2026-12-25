import Foundation

/// An animation the host draws on a `Stack` or an `Icon` (spec §10.5), with no plugin frames: each
/// loops every `period` seconds from when it is drawn.
public enum AnimationHint: String, Sendable, Decodable {
    case none, shimmer, pulse

    /// The seconds one loop takes.
    public static let period: TimeInterval = 1.5

    /// How opaque it is `elapsed` seconds after it was drawn: a pulse fades from 1 to 0.4 halfway
    /// through each loop and back, eased as a cosine; the others stay at 1.
    public func opacity(elapsed: TimeInterval) -> Double {
        guard self == .pulse else { return 1 }
        return 0.7 + 0.3 * cos(2 * .pi * elapsed / Self.period)
    }

    /// Where a shimmer's mask, three box widths wide with its dimmer band in the middle, is `elapsed`
    /// seconds after it was drawn, in box widths from the box's left edge: from -2, the band off the
    /// box's left, to 0, off its right, each loop.
    public func maskOffset(elapsed: TimeInterval) -> Double {
        -2 + 2 * (elapsed / Self.period).truncatingRemainder(dividingBy: 1)
    }
}
