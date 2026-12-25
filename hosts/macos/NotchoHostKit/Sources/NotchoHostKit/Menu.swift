import Foundation

extension Component {
    /// A button that opens a native menu of its `MenuItem` children (spec §10.5).
    public struct Menu: Sendable, Equatable, Decodable {
        public var label: String?
        /// The SF Symbol its icon maps to.
        public var symbol: String?

        public init(label: String? = nil, symbol: String? = nil) {
            (self.label, self.symbol) = (label, symbol)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            self.init(
                label: try props.decodeIfPresent(String.self, forKey: .label),
                symbol: try props.decodeIfPresent(String.self, forKey: .icon).map(IconMap.of(decoder).symbol))
        }

        private enum Keys: String, CodingKey {
            case label, icon
        }
    }

    /// One action in a `Menu`: `onSelect` when chosen.
    public struct MenuItem: Sendable, Equatable, Decodable {
        public var label: String
        /// The SF Symbol its icon maps to.
        public var symbol: String?
        /// Drawn in red.
        public var destructive: Bool
        /// Dimmed, and can't be chosen.
        public var disabled: Bool

        public init(label: String, symbol: String? = nil, destructive: Bool = false, disabled: Bool = false) {
            (self.label, self.symbol, self.destructive, self.disabled) = (label, symbol, destructive, disabled)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            self.init(
                label: try props.decode(String.self, forKey: .label),
                symbol: try props.decodeIfPresent(String.self, forKey: .icon).map(IconMap.of(decoder).symbol),
                destructive: try props.decodeIfPresent(Bool.self, forKey: .destructive) ?? false,
                disabled: try props.decodeIfPresent(Bool.self, forKey: .disabled) ?? false)
        }

        private enum Keys: String, CodingKey {
            case label, icon, destructive, disabled
        }
    }
}
