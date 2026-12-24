import CoreGraphics

/// How a `Stack` lays out its children along its direction (spec §10.5, §10.6), as the flex box the
/// simulator draws it with: its children in order with the gaps between and around them.
public struct StackPlan: Sendable, Equatable {
    public enum Item: Sendable, Equatable {
        /// The child at this index.
        case child(Int)
        /// Space of at least this length, which takes a share of the free space when `flexible`.
        case gap(CGFloat, flexible: Bool)
    }

    /// Where children sit across the stack.
    public enum Cross: Sendable, Equatable {
        case start, center, end
    }

    public let items: [Item]
    public let cross: Cross
    /// `align: stretch`: each child fills the stack across.
    public let stretches: Bool

    /// `children` are the stack's; a child grows when it has a `grow` above 0 or is a `Spacer`. The
    /// free space goes to growing children when there are any, so `justify` places the children
    /// only when none grows; otherwise `spacing` alone separates them.
    public init(_ stack: Component.Stack, children: [RenderNode]) {
        let grows = children.contains { node in
            if case .spacer = node.component { return true }
            return (node.layout.grow ?? 0) > 0
        }
        let between = !grows && stack.justify == .between && children.count > 1
        var items: [Item] = []
        for index in children.indices {
            if index > 0 && (stack.spacing > 0 || between) { items.append(.gap(stack.spacing, flexible: between)) }
            items.append(.child(index))
        }
        let edge = Item.gap(0, flexible: true)
        if !grows {
            switch stack.justify {
            case .center: items = [edge] + items + [edge]
            case .end: items.insert(edge, at: 0)
            // One child, or none, sits at the start, as CSS puts it.
            case .start, .between: if !between { items.append(edge) }
            }
        }
        self.items = items
        (cross, stretches) =
            switch stack.align {
            case .start: (.start, false)
            case .center: (.center, false)
            case .end: (.end, false)
            case .stretch: (.center, true)
            }
    }
}

extension Layout {
    /// The `width` held between `minWidth` and `maxWidth`, as CSS holds it; `nil` when there is none.
    public var clampedWidth: CGFloat? {
        width.map { Swift.min(Swift.max($0, minWidth ?? 0), maxWidth ?? .infinity) }
    }
}
