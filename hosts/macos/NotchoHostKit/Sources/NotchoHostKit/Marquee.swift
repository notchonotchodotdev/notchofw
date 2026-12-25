import CoreGraphics
import Foundation

extension Component.Text {
    /// How a `Text` that doesn't fit its box scrolls (spec §10.5), timed by the host: it waits
    /// `delay` seconds at its start, then moves at `speed` points a second, a copy following `gap`
    /// points behind, and loops where the copy takes the text's place.
    public struct Marquee: Sendable, Equatable, Decodable {
        /// The space between the text and the copy that follows it.
        public static let gap: CGFloat = 24

        public var speed: Double
        public var delay: Double

        public init(speed: Double = 30, delay: Double = 1.5) {
            (self.speed, self.delay) = (speed, delay)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            self.init(
                speed: try props.decodeIfPresent(Double.self, forKey: .speed) ?? 30,
                delay: try props.decodeIfPresent(Double.self, forKey: .delay) ?? 1.5)
        }

        private enum Keys: String, CodingKey {
            case speed, delay
        }

        /// Whether text `textWidth` wide overflows a box `boxWidth` wide, so it scrolls.
        public func scrolls(textWidth: CGFloat, boxWidth: CGFloat) -> Bool {
            textWidth > boxWidth
        }

        /// How far the text has moved toward its start `elapsed` seconds after it was drawn: 0 while
        /// it fits or waits.
        public func offset(elapsed: TimeInterval, textWidth: CGFloat, boxWidth: CGFloat) -> CGFloat {
            guard scrolls(textWidth: textWidth, boxWidth: boxWidth), elapsed > delay else { return 0 }
            return ((elapsed - delay) * speed).truncatingRemainder(dividingBy: textWidth + Self.gap)
        }
    }
}
