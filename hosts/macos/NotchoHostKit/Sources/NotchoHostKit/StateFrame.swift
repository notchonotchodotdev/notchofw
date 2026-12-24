import CoreGraphics
import Foundation

/// A `StateFrame` as the panels draw it (spec §8, §9.1): the protocol JSON's notch state, frame
/// and corner radii. The core resolves the appearance, so every radius is set.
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
    /// The shape's body in the core's top-left global space.
    public let frame: CGRect
    public let compact: Corners
    public let expanded: Corners

    /// `nil` for JSON that isn't a state frame.
    public init?(json: String) {
        guard let wire = try? JSONDecoder().decode(Wire.self, from: Data(json.utf8)) else { return nil }
        display = wire.display
        phase = wire.state.type
        frame = CGRect(x: wire.frame.x, y: wire.frame.y, width: wire.frame.width, height: wire.frame.height)
        compact = wire.appearance.cornerRadius.compact
        expanded = wire.appearance.cornerRadius.expanded
    }

    /// The shape to draw on the display whose bounds (in the core's global space) are `bounds`,
    /// display-local; `nil` while hidden. The open panel takes the expanded radii.
    public func shape(on bounds: CGRect) -> NotchShape? {
        let corners: Corners
        switch phase {
        case .hidden: return nil
        case .idle, .peek, .collapsing: corners = compact
        case .expanding, .expanded: corners = expanded
        }
        let local = frame.offsetBy(dx: -bounds.minX, dy: -bounds.minY)
        return NotchShape(frame: local, top: corners.top, bottom: corners.bottom)
    }

    private struct Wire: Decodable {
        struct State: Decodable { let type: Phase }
        struct Rect: Decodable { let x, y, width, height: CGFloat }
        struct Radii: Decodable { let compact, expanded: Corners }
        struct Appearance: Decodable { let cornerRadius: Radii }

        let display: String
        let state: State
        let frame: Rect
        let appearance: Appearance
    }
}
