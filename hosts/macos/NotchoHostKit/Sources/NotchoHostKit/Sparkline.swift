import CoreGraphics
import Foundation

extension Component {
    /// A small chart of `values`, oldest first (spec §10.5). Its geometry is decided here in a 1 × 1
    /// box, y down, as the simulator's SVG draws it, and drawn left to right in every language.
    public struct Sparkline: Sendable, Equatable, Decodable {
        public enum Kind: String, Sendable, Decodable {
            case line, bar
        }

        public var values: [Double]
        public var kind: Kind
        /// `nil`: the accent colour.
        public var color: NotchColor?
        public var lineWidth: CGFloat
        /// Fills the area under a line.
        public var fill: Bool
        public var min: Double?
        public var max: Double?

        public init(
            values: [Double], kind: Kind = .line, color: NotchColor? = nil, lineWidth: CGFloat = 1.5, fill: Bool = false,
            min: Double? = nil, max: Double? = nil
        ) {
            (self.values, self.kind, self.color, self.lineWidth) = (values, kind, color, lineWidth)
            (self.fill, self.min, self.max) = (fill, min, max)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            self.init(
                values: try props.decode([Double].self, forKey: .values),
                kind: try props.decodeIfPresent(Kind.self, forKey: .kind) ?? .line,
                color: try props.decodeIfPresent(String.self, forKey: .color).map(NotchColor.init),
                lineWidth: try props.decodeIfPresent(CGFloat.self, forKey: .lineWidth) ?? 1.5,
                fill: try props.decodeIfPresent(Bool.self, forKey: .fill) ?? false,
                min: try props.decodeIfPresent(Double.self, forKey: .min), max: try props.decodeIfPresent(Double.self, forKey: .max))
        }

        private enum Keys: String, CodingKey {
            case values, kind, color, lineWidth, fill, min, max
        }

        /// Each value's height, 0 at the bottom to 1 at the top: between `min` and `max`, each the
        /// values' own lowest or highest when left out, held within them; at the middle when there is
        /// no range (one value, or all equal).
        public var levels: [Double] {
            let low = min ?? values.min() ?? 0
            let high = max ?? values.max() ?? 0
            return values.map { high > low ? Swift.min(Swift.max(($0 - low) / (high - low), 0), 1) : 0.5 }
        }

        /// A line's points, from the first value at the left edge to the last at the right; one value
        /// spans the box. None for bars.
        public var points: [CGPoint] {
            guard kind == .line else { return [] }
            let levels = levels
            if levels.count == 1 { return [0, 1].map { CGPoint(x: $0, y: 1 - levels[0]) } }
            return levels.enumerated().map { CGPoint(x: Double($0) / Double(levels.count - 1), y: 1 - $1) }
        }

        /// The area filled under a line when `fill`: its points closed along the bottom edge.
        public var area: [CGPoint] {
            let points = points
            guard fill, !points.isEmpty else { return [] }
            return [CGPoint(x: 0, y: 1)] + points + [CGPoint(x: 1, y: 1)]
        }

        /// Bars sharing the width from the bottom, a fifth of each one's share left as the gap. None for a line.
        public var bars: [CGRect] {
            guard kind == .bar else { return [] }
            let share = 1 / Double(values.count)
            return levels.enumerated().map { CGRect(x: (Double($0) + 0.1) * share, y: 1 - $1, width: 0.8 * share, height: $1) }
        }

        /// What VoiceOver says of the values when the plugin says nothing (spec §19): the lowest, the
        /// highest and the last. Nil with no values.
        public var summary: String? {
            guard let low = values.min(), let high = values.max(), let last = values.last else { return nil }
            return String(localized: "Lowest \(low.formatted()), highest \(high.formatted()), last \(last.formatted())", bundle: .module)
        }
    }
}
