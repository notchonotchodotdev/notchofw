import CoreGraphics

/// How a `Stack` lays out its children along its direction (spec §10.5, §10.6), as the flex box the
/// simulator draws it with: its children in order with the gaps between them. A stack is as large
/// as its children; `justify` places them in a box larger than that (`placement`), except
/// `between`, whose flexible gaps spread them, so such a stack fills its axis.
public struct StackPlan: Sendable, Equatable {
    /// One child, drawn by its identity, so it keeps its state while the plan around it changes.
    public struct Entry: Sendable, Equatable, Identifiable {
        public let index: Int
        public let id: RenderNode.Identity
        /// The gap before it: `nil` for none.
        public let gap: Gap?
        /// It fills the stack's width or height: a growing child along the stack, every child
        /// across it under `align: stretch`.
        public let fillsWidth: Bool
        public let fillsHeight: Bool
    }

    /// Space of at least `length` between two children, which takes a share of the free space
    /// when `flexible`.
    public struct Gap: Sendable, Equatable {
        public let length: CGFloat
        public let flexible: Bool
        /// A fixed gap's size: `length` along the stack, nothing across it.
        public let size: CGSize

        public init(length: CGFloat, flexible: Bool, row: Bool) {
            (self.length, self.flexible) = (length, flexible)
            size = row ? CGSize(width: length, height: 0) : CGSize(width: 0, height: length)
        }
    }

    /// Where children sit across the stack.
    public enum Cross: Sendable, Equatable {
        case start, center, end
    }

    public let entries: [Entry]
    public let cross: Cross
    /// `align: stretch`: each child fills the stack across.
    public let stretches: Bool

    /// `children` are the stack's; a child grows when it has a `grow` above 0 or is a `Spacer`. The
    /// free space goes to growing children when there are any, so `between` spreads the children
    /// only when none grows; otherwise `spacing` alone separates them.
    public init(_ stack: Component.Stack, children: [RenderNode]) {
        let grows = children.map(\.grows)
        let between = !grows.contains(true) && stack.justify == .between && children.count > 1
        let row = stack.direction == .row
        (cross, stretches) =
            switch stack.align {
            case .start: (.start, false)
            case .center: (.center, false)
            case .end: (.end, false)
            case .stretch: (.center, true)
            }
        entries = children.indices.map { [stretches] index in
            let gap = index > 0 && (stack.spacing > 0 || between) ? Gap(length: stack.spacing, flexible: between, row: row) : nil
            return Entry(
                index: index, id: children[index].id, gap: gap, fillsWidth: row ? grows[index] : stretches,
                fillsHeight: row ? stretches : grows[index])
        }
    }

    /// Where `stack`'s children sit in a box larger than they need: `justify` along the stack,
    /// `align` across it (`between` and `stretch` at the start, as they fill it).
    public static func placement(of stack: Component.Stack) -> Placement {
        let along: Cross =
            switch stack.justify {
            case .start, .between: .start
            case .center: .center
            case .end: .end
            }
        let across: Cross =
            switch stack.align {
            case .start, .stretch: .start
            case .center: .center
            case .end: .end
            }
        return stack.direction == .row ? Placement(along, across) : Placement(across, along)
    }
}

/// Where a node's content sits in a box larger than it needs, horizontally then vertically; start
/// is leading, so it follows the layout direction.
public struct Placement: Sendable, Equatable {
    public let horizontal: StackPlan.Cross
    public let vertical: StackPlan.Cross

    public init(_ horizontal: StackPlan.Cross, _ vertical: StackPlan.Cross) {
        (self.horizontal, self.vertical) = (horizontal, vertical)
    }
}

extension RenderNode {
    /// A stack's children by its `justify` and `align`; anything else at the top start, as CSS
    /// puts a box's content.
    public var placement: Placement {
        if case .stack(let stack) = component { StackPlan.placement(of: stack) } else { Placement(.start, .start) }
    }

    /// It takes a share of its stack's free space.
    var grows: Bool {
        if case .spacer = component { return true }
        return (layout.grow ?? 0) > 0
    }
}

/// `minWidth` and `maxWidth` as CSS applies them to a box without a `width`. The content is drawn
/// with the offer it was measured with, never re-offered its own width, which a stack shares out
/// unevenly and so truncates a one-line text that has room (NOT-425).
public struct WidthBounds: Sendable, Equatable {
    public let min: CGFloat?
    public let max: CGFloat?

    /// The width offered to the content: `proposed` held between the bounds; `nil` (its ideal width)
    /// stays `nil`.
    public func offer(_ proposed: CGFloat?) -> CGFloat? {
        proposed.map { Swift.min(Swift.max($0, min ?? 0), max ?? .infinity) }
    }

    /// The box's width around content `content` wide when it is `offered` a width, as CSS's
    /// shrink-to-fit width: the content's, no wider than offered, held between the bounds (`minWidth`
    /// winning); a `maxWidth` never grows it (spec §10.6). Unbounded, it is the content's.
    public func width(content: CGFloat, offered: CGFloat?) -> CGFloat {
        guard min != nil || max != nil else { return content }
        return Swift.max(min ?? 0, Swift.min(content, offered ?? content, max ?? .infinity))
    }
}

extension Layout {
    /// The `width` held between `minWidth` and `maxWidth`, as CSS holds it (`minWidth` wins over a
    /// smaller `maxWidth`); `nil` when there is none.
    public var clampedWidth: CGFloat? {
        width.map { Swift.max(minWidth ?? 0, Swift.min($0, maxWidth ?? .infinity)) }
    }

    /// It has a `width` or a `height`; an unsized `Image` takes its pixels' size, as an `<img>` does.
    public var isSized: Bool { width != nil || height != nil }

    /// The bounds a node without a `width` keeps; one with a `width` has them in `clampedWidth`.
    public var widthBounds: WidthBounds {
        clampedWidth == nil ? WidthBounds(min: minWidth, max: maxWidth) : WidthBounds(min: nil, max: nil)
    }
}
