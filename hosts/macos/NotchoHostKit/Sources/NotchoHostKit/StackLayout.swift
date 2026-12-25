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
        /// Its share of the free space along the stack: its `grow`, 1 for a `Spacer`.
        public let grow: CGFloat
        /// The length it grows to at most: a row's child's `maxWidth`.
        public let maximum: CGFloat?
        /// It fills the stack's width or height: a growing child along the stack, every child
        /// without its own size across it under `align: stretch`.
        public let fillsWidth: Bool
        public let fillsHeight: Bool
    }

    /// Space of at least `length` between two children, which takes a share of the free space
    /// when `flexible`.
    public struct Gap: Sendable, Equatable {
        public let length: CGFloat
        public let flexible: Bool

        public init(length: CGFloat, flexible: Bool) {
            (self.length, self.flexible) = (length, flexible)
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
        let grow = children.map(\.grow)
        let grows = grow.map { $0 > 0 }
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
            let gap = index > 0 && (stack.spacing > 0 || between) ? Gap(length: stack.spacing, flexible: between) : nil
            return Entry(
                index: index, id: children[index].id, gap: gap, grow: grow[index], maximum: row ? children[index].layout.maxWidth : nil,
                fillsWidth: row ? grows[index] : stretches && children[index].layout.clampedWidth == nil,
                fillsHeight: row ? stretches && children[index].layout.height == nil : grows[index])
        }
    }

    /// Each child's length along the stack and the gap before it, as the simulator's flex box
    /// resolves them (spec §10.6), for children `bases` long at their own size and never shorter
    /// than `minimums`, in a stack `available` long. With no length (an ideal size) or an infinite
    /// one, each child keeps its size. With room, growing children share the free space by their
    /// `grow` (grows adding up to under 1 share only that fraction, as in CSS), one that reaches its
    /// maximum stopping there, or else `between`'s gaps share it equally. Short of room, each child
    /// gives up a share of the overflow in proportion to its size, one that reaches its minimum
    /// stopping there.
    public func lengths(bases: [CGFloat], minimums: [CGFloat], available: CGFloat?) -> (children: [CGFloat], gaps: [CGFloat]) {
        var gaps = entries.map { $0.gap?.length ?? 0 }
        guard let available, available.isFinite else { return (bases, gaps) }
        let free = available - gaps.reduce(0, +) - bases.reduce(0, +)
        guard free < 0 else {
            if entries.contains(where: { $0.grow > 0 }) { return (grown(bases, by: free), gaps) }
            let flexible = entries.indices.filter { entries[$0].gap?.flexible == true }
            for index in flexible { gaps[index] += free / CGFloat(flexible.count) }
            return (bases, gaps)
        }
        return (shrunk(bases, minimums, by: -free), gaps)
    }

    /// `bases` grown by their shares of `free`, those passing their maximum frozen there and the
    /// rest grown again (CSS's flexible lengths): grows adding up to under 1 take no more than that
    /// fraction of `free`.
    private func grown(_ bases: [CGFloat], by free: CGFloat, frozen: [Int: CGFloat] = [:]) -> [CGFloat] {
        let open = entries.indices.filter { frozen[$0] == nil }
        let grow = open.map { entries[$0].grow }.reduce(0, +)
        let left = free - frozen.map { $1 - bases[$0] }.reduce(0, +)
        let room = grow < 1 ? Swift.min(left, free * grow) : left
        let lengths = entries.indices.map { frozen[$0] ?? bases[$0] + (grow > 0 ? room * entries[$0].grow / grow : 0) }
        let over = open.compactMap { index in entries[index].maximum.flatMap { lengths[index] > $0 ? (index, $0) : nil } }
        guard over.isEmpty else { return grown(bases, by: free, frozen: frozen.merging(over) { $1 }) }
        return lengths
    }

    /// `bases` shrunk by `overflow` in proportion to each, those reaching their minimum frozen there
    /// and the rest shrunk again (CSS's flexible lengths).
    private func shrunk(_ bases: [CGFloat], _ minimums: [CGFloat], by overflow: CGFloat, frozen: Set<Int> = []) -> [CGFloat] {
        var lengths = bases.indices.map { frozen.contains($0) ? minimums[$0] : bases[$0] }
        let open = bases.indices.filter { !frozen.contains($0) }
        let weight = open.map { bases[$0] }.reduce(0, +)
        let short = overflow - frozen.map { bases[$0] - minimums[$0] }.reduce(0, +)
        guard weight > 0 else { return lengths }
        let below = open.filter { bases[$0] - short * bases[$0] / weight < minimums[$0] }
        guard below.isEmpty else { return shrunk(bases, minimums, by: overflow, frozen: frozen.union(below)) }
        for index in open { lengths[index] = bases[index] - short * bases[index] / weight }
        return lengths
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

extension Placement {
    /// Start and end follow the layout direction.
    init(_ align: Component.Overlay.Align) {
        switch align {
        case .topStart: self.init(.start, .start)
        case .top: self.init(.center, .start)
        case .topEnd: self.init(.end, .start)
        case .start: self.init(.start, .center)
        case .center: self.init(.center, .center)
        case .end: self.init(.end, .center)
        case .bottomStart: self.init(.start, .end)
        case .bottom: self.init(.center, .end)
        case .bottomEnd: self.init(.end, .end)
        }
    }
}

extension RenderNode {
    /// A stack's children by its `justify` and `align`, an overlay's by its `align` (spec §10.5), as
    /// the simulator's one-cell grid places them in its whole box; anything else at the top start,
    /// as CSS puts a box's content.
    public var placement: Placement {
        switch component {
        case .stack(let stack): StackPlan.placement(of: stack)
        case .overlay(let overlay): Placement(overlay.align)
        default: Placement(.start, .start)
        }
    }

    /// Its share of its stack's free space: 1 for a `Spacer`.
    var grow: CGFloat {
        if case .spacer = component { return 1 }
        return layout.grow ?? 0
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
