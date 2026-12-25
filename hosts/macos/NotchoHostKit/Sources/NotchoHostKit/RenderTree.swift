import CoreGraphics
import Foundation

/// A slot (spec §9.1, §10.1).
public enum Slot: String, Sendable, CaseIterable {
    case compactLeading, compactTrailing, expanded
}

/// A `RenderFrame` (spec §10.1) as the renderer reads it: each slot the frame names, `nil` where it
/// empties one. A slot left out is unchanged, so it isn't in `slots`; an unknown one is dropped.
public struct RenderFrame: Sendable, Equatable {
    public let plugin: String
    public let revision: UInt64
    public let slots: [Slot: RenderNode?]

    /// `nil` for JSON that isn't a render frame, or a tree that doesn't parse. The core has checked
    /// every tree (§10.2) and dropped what it doesn't know, so a tree that doesn't parse is a bug:
    /// the frame is dropped and the last good trees stay. `icons` maps `Icon` and `Button` names.
    public init?(json: String, icons: IconMap) {
        let decoder = JSONDecoder()
        decoder.userInfo[.icons] = icons
        guard let wire = try? decoder.decode(Wire.self, from: Data(json.utf8)) else { return nil }
        plugin = wire.plugin
        revision = wire.revision
        var slots: [Slot: RenderNode?] = [:]
        for (name, tree) in wire.slots {
            guard let slot = Slot(rawValue: name) else { continue }
            slots.updateValue(tree.map { RenderNode.identified([$0])[0] }, forKey: slot)
        }
        self.slots = slots
    }

    private struct Wire: Decodable {
        let plugin: String
        let revision: UInt64
        let slots: [String: RenderNode?]
    }
}

/// One node of a slot's tree, every prop read and defaulted (spec §10.5, §10.6).
public struct RenderNode: Sendable, Equatable, Identifiable {
    /// Who a node is among its siblings: its key, or its position when it has none or shares it
    /// with a sibling (the production fallback of spec §10.2). A view keeps its state while its
    /// identity stays.
    public enum Identity: Hashable, Sendable {
        case key(String)
        case position(Int)
    }

    public private(set) var id: Identity
    /// The component's name, as the protocol spells it.
    public let type: String
    public let component: Component
    public let layout: Layout
    /// A container's box style, and every component's opacity.
    public let style: BoxStyle
    /// The host-drawn animation a `Stack` or `Icon` asks for; the core lets no other carry one.
    public let animation: AnimationHint
    /// Interactive components' `accessibilityLabel`.
    public let accessibilityLabel: String?
    public let accessibilityHidden: Bool
    /// What assistive technology is told the node is, its state and its value (spec §19).
    public let accessibilityRole: AccessibilityRole?
    public let accessibilityState: AccessibilityState
    public let accessibilityValue: String?
    /// Handler name → handler id (spec §10.3).
    public let handlers: [String: String]
    public let children: [RenderNode]
    private let key: String?

    /// `nodes` as siblings, each with its identity.
    static func identified(_ nodes: [RenderNode]) -> [RenderNode] {
        var counts: [String: Int] = [:]
        for key in nodes.compactMap(\.key) { counts[key, default: 0] += 1 }
        return nodes.enumerated().map { position, node in
            var node = node
            node.id = node.key.flatMap { counts[$0] == 1 ? .key($0) : nil } ?? .position(position)
            return node
        }
    }
}

extension RenderNode {
    /// The `src` of every `Image` in the tree, depth first.
    public var imageSources: [String] {
        let own: [String] = if case .image(let image) = component { [image.src] } else { [] }
        return own + children.flatMap(\.imageSources)
    }
}

extension RenderNode: Decodable {
    private enum Keys: String, CodingKey {
        case type, key, props, handlers, children
    }

    private enum Accessibility: String, CodingKey {
        case accessibilityLabel, accessibilityHidden, accessibilityRole, accessibilityState, accessibilityValue
    }

    private enum Hint: String, CodingKey {
        case animation
    }

    public init(from decoder: any Decoder) throws {
        let node = try decoder.container(keyedBy: Keys.self)
        let props = try node.superDecoder(forKey: .props)
        let accessibility = try props.container(keyedBy: Accessibility.self)
        id = .position(0)
        key = try node.decodeIfPresent(String.self, forKey: .key)
        type = try node.decode(String.self, forKey: .type)
        component = try Component(type: type, props: props)
        layout = try Layout(from: props)
        style = try BoxStyle(from: props)
        animation = try props.container(keyedBy: Hint.self).decodeIfPresent(AnimationHint.self, forKey: .animation) ?? .none
        accessibilityLabel = try accessibility.decodeIfPresent(String.self, forKey: .accessibilityLabel)
        accessibilityHidden = try accessibility.decodeIfPresent(Bool.self, forKey: .accessibilityHidden) ?? false
        accessibilityRole = try accessibility.decodeIfPresent(AccessibilityRole.self, forKey: .accessibilityRole)
        accessibilityState = try accessibility.decodeIfPresent(AccessibilityState.self, forKey: .accessibilityState) ?? AccessibilityState()
        accessibilityValue = try accessibility.decodeIfPresent(String.self, forKey: .accessibilityValue)
        handlers = try node.decodeIfPresent([String: String].self, forKey: .handlers) ?? [:]
        children = Self.identified(try node.decodeIfPresent([RenderNode].self, forKey: .children) ?? [])
    }
}

/// The layout props every component takes (spec §10.6), in points; `nil` when left out.
public struct Layout: Sendable, Equatable, Decodable {
    public var padding: CGFloat?
    public var width: CGFloat?
    public var height: CGFloat?
    public var minWidth: CGFloat?
    public var maxWidth: CGFloat?
    /// The share of its `Stack`'s free space.
    public var grow: CGFloat?

    public init(
        padding: CGFloat? = nil, width: CGFloat? = nil, height: CGFloat? = nil, minWidth: CGFloat? = nil, maxWidth: CGFloat? = nil,
        grow: CGFloat? = nil
    ) {
        (self.padding, self.width, self.height, self.minWidth, self.maxWidth, self.grow) = (
            padding, width, height, minWidth, maxWidth, grow
        )
    }
}

/// The box style props (spec §10.5): a container's background, corner radius and border, and every
/// component's opacity, defaults applied. The core lets only `Stack` and `Overlay` carry the first
/// three, so any node reads them.
public struct BoxStyle: Sendable, Equatable, Decodable {
    /// The colour of a border given only a width.
    public static let defaultBorderColor = NotchColor.named("tertiary")

    /// A border drawn inside the box.
    public struct Border: Sendable, Equatable {
        public var width: CGFloat
        public var color: NotchColor

        public init(width: CGFloat, color: NotchColor) {
            (self.width, self.color) = (width, color)
        }
    }

    public var background: NotchColor?
    /// Above half the shorter side, a capsule.
    public var radius: CGFloat
    /// `nil`: none, as when the width is 0.
    public var border: Border?
    public var opacity: Double

    public init(background: NotchColor? = nil, radius: CGFloat = 0, border: Border? = nil, opacity: Double = 1) {
        (self.background, self.radius, self.border, self.opacity) = (background, radius, border, opacity)
    }

    /// A rounded box clips its children to its corners; a square one clips nothing.
    public var clips: Bool { radius > 0 }

    public init(from decoder: any Decoder) throws {
        let props = try decoder.container(keyedBy: Keys.self)
        let color = try props.decodeIfPresent(String.self, forKey: .borderColor).map(NotchColor.init)
        // A colour alone draws 1 pt; a width alone, the default colour.
        let width = try props.decodeIfPresent(CGFloat.self, forKey: .borderWidth) ?? (color == nil ? 0 : 1)
        self.init(
            background: try props.decodeIfPresent(String.self, forKey: .background).map(NotchColor.init),
            radius: try props.decodeIfPresent(CGFloat.self, forKey: .radius) ?? 0,
            border: width > 0 ? Border(width: width, color: color ?? Self.defaultBorderColor) : nil,
            opacity: try props.decodeIfPresent(Double.self, forKey: .opacity) ?? 1)
    }

    private enum Keys: String, CodingKey {
        case background, radius, borderColor, borderWidth, opacity
    }
}

/// A component and its own props (spec §10.5), defaults applied.
public enum Component: Sendable, Equatable {
    case stack(Stack)
    case overlay(Overlay)
    case spacer(Spacer)
    case divider
    case text(Text)
    case dateText(DateText)
    case icon(Icon)
    case image(Image)
    case button(Button)
    case toggle(Toggle)
    case slider(Slider)
    case progressBar(ProgressBar)
    case progressRing(ProgressRing)
    case textField(TextField)
    case list
    case pressable(Pressable)
    case sparkline(Sparkline)
    case menu(Menu)
    case menuItem(MenuItem)

    init(type: String, props: any Decoder) throws {
        switch type {
        case "Stack": self = .stack(try Stack(from: props))
        case "Overlay": self = .overlay(try Overlay(from: props))
        case "Spacer": self = .spacer(try Spacer(from: props))
        case "Divider": self = .divider
        case "Text": self = .text(try Text(from: props))
        case "DateText": self = .dateText(try DateText(from: props))
        case "Icon": self = .icon(try Icon(from: props))
        case "Image": self = .image(try Image(from: props))
        case "Button": self = .button(try Button(from: props))
        case "Toggle": self = .toggle(try Toggle(from: props))
        case "Slider": self = .slider(try Slider(from: props))
        case "ProgressBar": self = .progressBar(try ProgressBar(from: props))
        case "ProgressRing": self = .progressRing(try ProgressRing(from: props))
        case "TextField": self = .textField(try TextField(from: props))
        case "List": self = .list
        case "Pressable": self = .pressable(try Pressable(from: props))
        case "Sparkline": self = .sparkline(try Sparkline(from: props))
        case "Menu": self = .menu(try Menu(from: props))
        case "MenuItem": self = .menuItem(try MenuItem(from: props))
        // not localized: a decoding error, which is logged
        default: throw DecodingError.dataCorrupted(.init(codingPath: props.codingPath, debugDescription: "unknown component \(type)"))
        }
    }

    public struct Stack: Sendable, Equatable, Decodable {
        public enum Direction: String, Sendable, Decodable {
            case row, column
        }

        public enum Align: String, Sendable, Decodable {
            case start, center, end, stretch
        }

        public enum Justify: String, Sendable, Decodable {
            case start, center, end, between
        }

        public var direction = Direction.column
        public var spacing: CGFloat = 0
        public var align = Align.start
        public var justify = Justify.start

        public init(direction: Direction = .column, spacing: CGFloat = 0, align: Align = .start, justify: Justify = .start) {
            (self.direction, self.spacing, self.align, self.justify) = (direction, spacing, align, justify)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            direction = try props.decodeIfPresent(Direction.self, forKey: .direction) ?? direction
            spacing = try props.decodeIfPresent(CGFloat.self, forKey: .spacing) ?? spacing
            align = try props.decodeIfPresent(Align.self, forKey: .align) ?? align
            justify = try props.decodeIfPresent(Justify.self, forKey: .justify) ?? justify
        }

        private enum Keys: String, CodingKey {
            case direction, spacing, align, justify
        }
    }

    public struct Overlay: Sendable, Equatable, Decodable {
        /// Start and end follow the layout direction.
        public enum Align: String, Sendable, Decodable {
            case topStart, top, topEnd, start, center, end, bottomStart, bottom, bottomEnd
        }

        public var align = Align.center

        public init(align: Align = .center) {
            self.align = align
        }

        public init(from decoder: any Decoder) throws {
            align = try decoder.container(keyedBy: Keys.self).decodeIfPresent(Align.self, forKey: .align) ?? align
        }

        private enum Keys: String, CodingKey {
            case align
        }
    }

    public struct Spacer: Sendable, Equatable, Decodable {
        public var minLength: CGFloat = 0

        public init(minLength: CGFloat = 0) {
            self.minLength = minLength
        }

        public init(from decoder: any Decoder) throws {
            minLength = try decoder.container(keyedBy: Keys.self).decodeIfPresent(CGFloat.self, forKey: .minLength) ?? minLength
        }

        private enum Keys: String, CodingKey {
            case minLength
        }
    }

    public struct Text: Sendable, Equatable, Decodable {
        public enum Content: Sendable, Equatable {
            case value(String)
            /// Formatted by the host in the system locale when drawn (spec §10.5).
            case format(TextFormat)
        }

        public enum Style: String, Sendable, Decodable {
            case largeTitle, title, headline, body, callout, subheadline, footnote, caption
        }

        public enum Weight: String, Sendable, Decodable {
            case regular, medium, semibold, bold
        }

        public var content: Content
        public var style = Style.body
        /// `nil`: the primary colour.
        public var color: NotchColor?
        /// `nil`: no limit.
        public var lines: Int?
        public var weight = Weight.regular
        /// Digits of one width.
        public var tabularDigits = false
        /// Scrolls the text on one line when it doesn't fit; `nil`: none.
        public var marquee: Marquee?

        public init(
            content: Content, style: Style = .body, color: NotchColor? = nil, lines: Int? = nil, weight: Weight = .regular,
            tabularDigits: Bool = false, marquee: Marquee? = nil
        ) {
            (self.content, self.style, self.color, self.lines, self.weight, self.tabularDigits) = (
                content, style, color, lines, weight, tabularDigits
            )
            self.marquee = marquee
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            if let value = try props.decodeIfPresent(String.self, forKey: .value) {
                content = .value(value)
            } else {
                content = .format(try props.decode(TextFormat.self, forKey: .format))
            }
            style = try props.decodeIfPresent(Style.self, forKey: .style) ?? style
            color = try props.decodeIfPresent(String.self, forKey: .color).map(NotchColor.init)
            lines = try props.decodeIfPresent(Int.self, forKey: .lines)
            weight = try props.decodeIfPresent(Weight.self, forKey: .weight) ?? weight
            tabularDigits = try props.decodeIfPresent(Bool.self, forKey: .tabularDigits) ?? tabularDigits
            // `true` for the defaults, `false` for none, or its options.
            if let on = try? props.decodeIfPresent(Bool.self, forKey: .marquee) {
                marquee = on ? Marquee() : nil
            } else {
                marquee = try props.decodeIfPresent(Marquee.self, forKey: .marquee)
            }
        }

        private enum Keys: String, CodingKey {
            case value, format, style, color, lines, weight, tabularDigits, marquee
        }
    }

    /// A `Text.format` (spec §10.5).
    public enum TextFormat: Sendable, Equatable, Decodable {
        case number(Number)
        case date(Date)
        case relative(value: Double, unit: RelativeUnit)

        public struct Number: Sendable, Equatable, Decodable {
            public enum Style: String, Sendable, Decodable {
                case decimal, percent, currency
            }

            public enum Notation: String, Sendable, Decodable {
                case standard, compact
            }

            public var value: Double
            public var style: Style
            /// A three-letter ISO 4217 code, with `currency` only.
            public var currency: String?
            public var minimumFractionDigits: Int?
            public var maximumFractionDigits: Int?
            public var notation: Notation

            public init(
                value: Double, style: Style = .decimal, currency: String? = nil, minimumFractionDigits: Int? = nil,
                maximumFractionDigits: Int? = nil, notation: Notation = .standard
            ) {
                (self.value, self.style, self.currency) = (value, style, currency)
                (self.minimumFractionDigits, self.maximumFractionDigits, self.notation) = (
                    minimumFractionDigits, maximumFractionDigits, notation
                )
            }

            public init(from decoder: any Decoder) throws {
                let props = try decoder.container(keyedBy: Keys.self)
                self.init(
                    value: try props.decode(Double.self, forKey: .value),
                    style: try props.decodeIfPresent(Style.self, forKey: .style) ?? .decimal,
                    currency: try props.decodeIfPresent(String.self, forKey: .currency),
                    minimumFractionDigits: try props.decodeIfPresent(Int.self, forKey: .minimumFractionDigits),
                    maximumFractionDigits: try props.decodeIfPresent(Int.self, forKey: .maximumFractionDigits),
                    notation: try props.decodeIfPresent(Notation.self, forKey: .notation) ?? .standard)
            }

            private enum Keys: String, CodingKey {
                case value, style, currency, minimumFractionDigits, maximumFractionDigits, notation
            }
        }

        public struct Date: Sendable, Equatable, Decodable {
            public enum Length: String, Sendable, Decodable {
                case full, long, medium, short
            }

            /// Epoch ms.
            public var value: Double
            /// Neither given: the date at `medium`.
            public var dateStyle: Length?
            public var timeStyle: Length?

            public init(value: Double, dateStyle: Length? = nil, timeStyle: Length? = nil) {
                (self.value, self.dateStyle, self.timeStyle) = (value, dateStyle, timeStyle)
            }
        }

        public enum RelativeUnit: String, Sendable, Decodable {
            case second, minute, hour, day, week, month, year
        }

        private struct Relative: Decodable {
            let value: Double
            let unit: RelativeUnit
        }

        private enum Keys: String, CodingKey {
            case number, date, relative
        }

        public init(from decoder: any Decoder) throws {
            let format = try decoder.container(keyedBy: Keys.self)
            if let number = try format.decodeIfPresent(Number.self, forKey: .number) {
                self = .number(number)
            } else if let date = try format.decodeIfPresent(Date.self, forKey: .date) {
                self = .date(date)
            } else {
                let relative = try format.decode(Relative.self, forKey: .relative)
                self = .relative(value: relative.value, unit: relative.unit)
            }
        }
    }

    public struct DateText: Sendable, Equatable, Decodable {
        public enum Style: String, Sendable, Decodable {
            case clock, time, timer, relative
        }

        /// Epoch ms; `clock` needs none.
        public var date: Double?
        public var style: Style
        public var countsDown: Bool
        /// `Text`'s style, weight and colour (`nil`: the primary colour).
        public var textStyle: Text.Style
        public var weight: Text.Weight
        public var color: NotchColor?
        /// Digits of one width, so a ticking time doesn't jitter.
        public var tabularDigits: Bool

        public init(
            date: Double? = nil, style: Style, countsDown: Bool = false, textStyle: Text.Style = .body, weight: Text.Weight = .regular,
            color: NotchColor? = nil, tabularDigits: Bool = true
        ) {
            (self.date, self.style, self.countsDown) = (date, style, countsDown)
            (self.textStyle, self.weight, self.color, self.tabularDigits) = (textStyle, weight, color, tabularDigits)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            self.init(
                date: try props.decodeIfPresent(Double.self, forKey: .date), style: try props.decode(Style.self, forKey: .style),
                countsDown: try props.decodeIfPresent(Bool.self, forKey: .countsDown) ?? false,
                textStyle: try props.decodeIfPresent(Text.Style.self, forKey: .textStyle) ?? .body,
                weight: try props.decodeIfPresent(Text.Weight.self, forKey: .weight) ?? .regular,
                color: try props.decodeIfPresent(String.self, forKey: .color).map(NotchColor.init),
                tabularDigits: try props.decodeIfPresent(Bool.self, forKey: .tabularDigits) ?? true)
        }

        private enum Keys: String, CodingKey {
            case date, style, countsDown, textStyle, weight, color, tabularDigits
        }
    }

    public struct Icon: Sendable, Equatable, Decodable {
        /// The SF Symbol its name maps to (spec §10.5), or the placeholder.
        public var symbol: String
        public var size: CGFloat
        /// `nil`: the primary colour.
        public var color: NotchColor?

        public init(symbol: String, size: CGFloat = 16, color: NotchColor? = nil) {
            (self.symbol, self.size, self.color) = (symbol, size, color)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            self.init(
                symbol: IconMap.of(decoder).symbol(try props.decode(String.self, forKey: .name)),
                size: try props.decodeIfPresent(CGFloat.self, forKey: .size) ?? 16,
                color: try props.decodeIfPresent(String.self, forKey: .color).map(NotchColor.init))
        }

        private enum Keys: String, CodingKey {
            case name, size, color
        }
    }

    /// Its `width` and `height` are the layout's.
    public struct Image: Sendable, Equatable, Decodable {
        public enum Fit: String, Sendable, Decodable {
            case contain, cover
        }

        /// A package path or an `https:` URL; the core loads the pixels (spec §10.5).
        public var src: String
        public var fit: Fit
        public var radius: CGFloat

        public init(src: String, fit: Fit = .contain, radius: CGFloat = 0) {
            (self.src, self.fit, self.radius) = (src, fit, radius)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            self.init(
                src: try props.decode(String.self, forKey: .src), fit: try props.decodeIfPresent(Fit.self, forKey: .fit) ?? .contain,
                radius: try props.decodeIfPresent(CGFloat.self, forKey: .radius) ?? 0)
        }

        private enum Keys: String, CodingKey {
            case src, fit, radius
        }
    }

    public struct Button: Sendable, Equatable, Decodable {
        public enum Variant: String, Sendable, Decodable {
            case primary, secondary, plain, destructive
        }

        public var label: String?
        /// The SF Symbol its icon maps to.
        public var symbol: String?
        public var variant: Variant
        /// The tint; `nil`: the variant's own colour.
        public var color: NotchColor?

        public init(label: String? = nil, symbol: String? = nil, variant: Variant = .secondary, color: NotchColor? = nil) {
            (self.label, self.symbol, self.variant, self.color) = (label, symbol, variant, color)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            self.init(
                label: try props.decodeIfPresent(String.self, forKey: .label),
                symbol: try props.decodeIfPresent(String.self, forKey: .icon).map(IconMap.of(decoder).symbol),
                variant: try props.decodeIfPresent(Variant.self, forKey: .variant) ?? .secondary,
                color: try props.decodeIfPresent(String.self, forKey: .color).map(NotchColor.init))
        }

        private enum Keys: String, CodingKey {
            case label, icon, variant, color
        }
    }

    public struct Toggle: Sendable, Equatable, Decodable {
        public var value: Bool
        public var label: String

        public init(value: Bool, label: String) {
            (self.value, self.label) = (value, label)
        }
    }

    public struct Slider: Sendable, Equatable, Decodable {
        public var value: Double
        public var min: Double
        public var max: Double
        /// `nil`: continuous.
        public var step: Double?
        /// The tint; `nil`: the system accent.
        public var color: NotchColor?

        public init(value: Double, min: Double, max: Double, step: Double? = nil, color: NotchColor? = nil) {
            (self.value, self.min, self.max, self.step, self.color) = (value, min, max, step, color)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            self.init(
                value: try props.decode(Double.self, forKey: .value), min: try props.decode(Double.self, forKey: .min),
                max: try props.decode(Double.self, forKey: .max), step: try props.decodeIfPresent(Double.self, forKey: .step),
                color: try props.decodeIfPresent(String.self, forKey: .color).map(NotchColor.init))
        }

        private enum Keys: String, CodingKey {
            case value, min, max, step, color
        }
    }

    public struct ProgressBar: Sendable, Equatable, Decodable {
        /// 0–1; `nil`: indeterminate.
        public var value: Double?
        public var color: NotchColor?

        public init(value: Double? = nil, color: NotchColor? = nil) {
            (self.value, self.color) = (value, color)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            self.init(
                value: try props.decodeIfPresent(Double.self, forKey: .value),
                color: try props.decodeIfPresent(String.self, forKey: .color).map(NotchColor.init))
        }

        private enum Keys: String, CodingKey {
            case value, color
        }
    }

    public struct ProgressRing: Sendable, Equatable, Decodable {
        /// 0–1; `nil`: indeterminate.
        public var value: Double?
        public var size: CGFloat
        public var lineWidth: CGFloat
        public var color: NotchColor?

        public init(value: Double? = nil, size: CGFloat = 20, lineWidth: CGFloat = 3, color: NotchColor? = nil) {
            (self.value, self.size, self.lineWidth, self.color) = (value, size, lineWidth, color)
        }

        public init(from decoder: any Decoder) throws {
            let props = try decoder.container(keyedBy: Keys.self)
            self.init(
                value: try props.decodeIfPresent(Double.self, forKey: .value),
                size: try props.decodeIfPresent(CGFloat.self, forKey: .size) ?? 20,
                lineWidth: try props.decodeIfPresent(CGFloat.self, forKey: .lineWidth) ?? 3,
                color: try props.decodeIfPresent(String.self, forKey: .color).map(NotchColor.init))
        }

        private enum Keys: String, CodingKey {
            case value, size, lineWidth, color
        }
    }

    public struct TextField: Sendable, Equatable, Decodable {
        public var value: String
        public var placeholder: String?

        public init(value: String, placeholder: String? = nil) {
            (self.value, self.placeholder) = (value, placeholder)
        }
    }

    /// An interactive container: its children are its look.
    public struct Pressable: Sendable, Equatable, Decodable {
        /// Sends no `onPress`, and reads as dimmed.
        public var disabled: Bool

        public init(disabled: Bool = false) {
            self.disabled = disabled
        }

        public init(from decoder: any Decoder) throws {
            self.init(disabled: try decoder.container(keyedBy: Keys.self).decodeIfPresent(Bool.self, forKey: .disabled) ?? false)
        }

        private enum Keys: String, CodingKey {
            case disabled
        }

        /// The only style the host draws on it, an opacity, as the simulator's stylesheet does: 0.8
        /// while hovered, 0.6 while pressed, none while disabled.
        public static func highlight(hovered: Bool, pressed: Bool, enabled: Bool) -> Double {
            guard enabled else { return 1 }
            return pressed ? 0.6 : hovered ? 0.8 : 1
        }
    }
}
