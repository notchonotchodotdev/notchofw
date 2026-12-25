import CoreGraphics
import Foundation

/// A `StateFrame` as the panels draw it (spec §8, §9.1, §15.5): the protocol JSON's notch state,
/// frame, animation and look. The core resolves the appearance, so every radius is set.
public struct StateFrame: Sendable, Equatable {
    /// The protocol's `NotchState`, without what drawing doesn't need.
    public enum Phase: String, Sendable, Decodable {
        case hidden, idle, peek, expanding, expanded, collapsing
    }

    public struct Corners: Sendable, Equatable, Decodable {
        public let top: CGFloat
        public let bottom: CGFloat
    }

    public let display: String
    public let phase: Phase
    /// Opening or open: the panel then takes the expanded radii and casts the shadow.
    public var isOpen: Bool { phase == .expanding || phase == .expanded }
    /// Open with the keyboard: opened by the hotkey or a click (spec §15.2).
    public let focused: Bool
    /// Opening or open for an alert (spec §9.4), not by the user.
    public let alert: Bool
    /// The plugins whose trees the notch shows (spec §9.1): the compact owner's compact slots and
    /// the page's expanded slot, each `nil` for none.
    public let compactPlugin: String?
    public let pagePlugin: String?
    /// Every page in order while `pagePlugin` shows, for the page dots (spec §9.2).
    public let pages: [String]
    /// The shape's body in the core's top-left global space.
    public let frame: CGRect
    public let compact: Corners
    public let expanded: Corners
    public let background: NotchColor
    public let border: NotchLook.Border?
    /// The appearance's; drawn under the expanded panel only.
    public let shadow: NotchLook.Shadow?
    public let motion: NotchLook.Motion

    /// `nil` for JSON that isn't a state frame.
    public init?(json: String) {
        guard let wire = try? JSONDecoder().decode(Wire.self, from: Data(json.utf8)) else { return nil }
        let look = wire.appearance
        display = wire.display
        phase = wire.state.type
        focused = wire.state.value?.focused ?? false
        alert = wire.state.value?.openedBy == "alert"
        (compactPlugin, pagePlugin) = (wire.visible?.compact, wire.visible?.page)
        pages = wire.visible?.pages ?? []
        frame = CGRect(x: wire.frame.x, y: wire.frame.y, width: wire.frame.width, height: wire.frame.height)
        compact = look.cornerRadius.compact
        expanded = look.cornerRadius.expanded
        background = NotchColor(look.background ?? "#000000")
        border = look.border.map { NotchLook.Border(width: $0.width, color: NotchColor($0.color)) }
        shadow = look.shadow.map { NotchLook.Shadow(radius: $0.radius, opacity: $0.opacity) }
        motion =
            switch (wire.animation.type, wire.animation.value) {
            case ("spring", let spring?): .spring(response: spring.response, dampingFraction: spring.dampingFraction)
            case ("crossFade", _): .crossFade
            default: .jump
            }
    }

    /// What to draw on the display whose bounds (in the core's global space) are `bounds`, its
    /// shape display-local, the compact slots beside its `notch` (display-local; `nil` for the
    /// island); `nil` while hidden. Opening and open, the panel takes the expanded radii and casts
    /// the shadow.
    public func look(on bounds: CGRect, notch: CGRect? = nil) -> NotchLook? {
        guard phase != .hidden else { return nil }
        let corners = isOpen ? expanded : compact
        let local = frame.offsetBy(dx: -bounds.minX, dy: -bounds.minY)
        return NotchLook(
            shape: NotchShape(frame: local, top: corners.top, bottom: corners.bottom), background: background, border: border,
            shadow: isOpen ? shadow : nil, motion: motion, compactSlots: CompactSlots(shape: local, notch: notch))
    }

    private struct Wire: Decodable {
        struct State: Decodable {
            struct Opened: Decodable {
                let focused: Bool
                let openedBy: String?
            }
            let type: Phase
            let value: Opened?
        }
        struct Rect: Decodable { let x, y, width, height: CGFloat }
        struct Spring: Decodable { let response, dampingFraction: Double }
        struct Animation: Decodable {
            let type: String
            let value: Spring?
        }
        struct Radii: Decodable { let compact, expanded: Corners }
        struct Border: Decodable {
            let width: CGFloat
            let color: String
        }
        struct Shadow: Decodable { let radius, opacity: CGFloat }
        struct Appearance: Decodable {
            let cornerRadius: Radii
            let background: String?
            let border: Border?
            let shadow: Shadow?
        }

        let display: String
        let state: State
        let frame: Rect
        let animation: Animation
        let appearance: Appearance
        /// Left out: none shown.
        let visible: Visible?

        struct Visible: Decodable {
            let compact, page: String?
            /// Left out by a core that predates the page dots.
            let pages: [String]?
        }
    }
}

/// What a panel draws for one state frame (spec §9.1, §15.5) and how it gets there.
public struct NotchLook: Sendable, Equatable {
    public struct Border: Sendable, Equatable {
        public let width: CGFloat
        public let color: NotchColor
    }

    public struct Shadow: Sendable, Equatable {
        public let radius: CGFloat
        public let opacity: CGFloat
    }

    /// The protocol's `Animation`.
    public enum Motion: Sendable, Equatable {
        /// The protocol's `none`: jump.
        case jump
        case spring(response: Double, dampingFraction: Double)
        /// Reduce Motion: jump and fade over 150 ms (spec §8.2).
        case crossFade
    }

    /// Display-local, so panel-local.
    public let shape: NotchShape
    public let background: NotchColor
    public let border: Border?
    public let shadow: Shadow?
    public let motion: Motion
    /// Where the compact slots' trees go, shape-local.
    public let compactSlots: CompactSlots
}

/// A protocol `Color`: `#RGB`, `#RRGGBB` or `#RRGGBBAA` as components 0–1, or a semantic name for
/// the host to map to a system colour.
public enum NotchColor: Sendable, Equatable {
    case rgba(red: Double, green: Double, blue: Double, alpha: Double)
    case named(String)

    /// Text that isn't a hex colour is a name; the host draws a name it doesn't know as black.
    public init(_ text: String) {
        let digits = text.dropFirst()
        guard text.hasPrefix("#"), [3, 6, 8].contains(digits.count), let value = UInt32(digits, radix: 16) else {
            self = .named(text)
            return
        }
        let wide = digits.count == 3 ? Self.widen(value) << 8 | 0xFF : digits.count == 6 ? value << 8 | 0xFF : value
        let channel = { (shift: UInt32) in Double((wide >> shift) & 0xFF) / 255 }
        self = .rgba(red: channel(24), green: channel(16), blue: channel(8), alpha: channel(0))
    }

    /// `0xRGB` as `0xRRGGBB`.
    private static func widen(_ value: UInt32) -> UInt32 {
        [8, 4, 0].reduce(0) { wide, shift in wide << 8 | ((value >> UInt32(shift)) & 0xF) * 0x11 }
    }
}
