import CoreGraphics

/// Where the compact slots' trees go in the shape (spec §9.1), shape-local: beside the notch, or the
/// island on a display without one, as tall as it, 12 pt in from the shape's outer edges, as the
/// simulator places them. The app clips each tree to its box (§10.5), so content wider than its slot
/// is cut at the notch and content taller than the notch at its bottom.
public struct CompactSlots: Sendable, Equatable {
    /// The core's island, centred in the shape (`notcho-core::geometry::ISLAND`).
    static let island = CGSize(width: 200, height: 32)
    static let inset: CGFloat = 12

    public let leading: CGRect
    public let trailing: CGRect

    /// `shape` and `notch` are display-local; `notch` is `nil` where the core draws the island.
    public init(shape: CGRect, notch: CGRect?) {
        let centre =
            notch
            ?? CGRect(x: shape.midX - Self.island.width / 2, y: shape.minY, width: Self.island.width, height: Self.island.height)
        let local = centre.offsetBy(dx: -shape.minX, dy: -shape.minY)
        leading = CGRect(x: Self.inset, y: local.minY, width: max(0, local.minX - Self.inset), height: local.height)
        trailing = CGRect(x: local.maxX, y: local.minY, width: max(0, shape.width - local.maxX - Self.inset), height: local.height)
    }
}

extension PanelContent {
    /// The expanded slot shows another tree owner than `old` did (it opens, closes, turns to another
    /// page or a new run), so it animates in and out (spec §15.5); a newer tree of the same owner
    /// just redraws.
    public func expandedTransitions(from old: PanelContent) -> Bool {
        owners[.expanded] != old.owners[.expanded]
    }
}
