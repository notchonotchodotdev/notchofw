import CoreGraphics

/// Where the pointer is: on which display, display-local.
public struct Pointer: Sendable, Equatable {
    public let display: String
    public let location: CGPoint

    public init(display: String, location: CGPoint) {
        self.display = display
        self.location = location
    }
}

/// A panel the pointer came onto or left: it takes the mouse and the notch is hovered while
/// `isOver`, and ignores the mouse otherwise.
public struct Change: Sendable, Equatable {
    public let display: String
    public let isOver: Bool
}

/// Click-through and hover for every panel (ADR 0002): a panel takes the pointer exactly while it
/// is over the shape the notch is moving to, with no margin. The monitors report every move and
/// the host every shape change; only changes come back, so the adapter flips
/// `ignoresMouseEvents` and tells the core only when the answer changes.
public struct ClickThrough: Sendable {
    private var pointer: Pointer?
    private var shapes: [String: NotchShape] = [:]
    private var over: Set<String> = []

    public init() {}

    /// The displays something is drawn on, sorted.
    public var drawn: [String] { shapes.keys.sorted() }

    public func isOver(display: String) -> Bool {
        over.contains(display)
    }

    /// `nil` when the pointer is on no display.
    public mutating func pointerMoved(to pointer: Pointer?) -> [Change] {
        self.pointer = pointer
        return decide()
    }

    /// The shape the notch on `display` is moving to; `nil` when nothing is drawn there (hidden,
    /// or the display is gone). Decided again with the last pointer location.
    public mutating func shapeChanged(display: String, to shape: NotchShape?) -> [Change] {
        shapes[display] = shape
        return decide()
    }

    private mutating func decide() -> [Change] {
        var now: Set<String> = []
        if let pointer, shapes[pointer.display]?.contains(pointer.location) == true {
            now.insert(pointer.display)
        }
        let changes = over.symmetricDifference(now).sorted().map { Change(display: $0, isOver: now.contains($0)) }
        over = now
        return changes
    }
}
