import Foundation
import Testing

@testable import NotchoHostKit

/// One tree of the shared render corpus (spec §17), with the slot it is drawn in, for a
/// right-to-left case the locale, and what every renderer must draw it as.
struct CorpusFixture: Decodable {
    let name: String
    let slot: String
    let locale: String?
    let tree: Tree
    let expect: Expect

    /// Renderer-independent expectations, which the simulator's tests check too: the component
    /// types in tree order, a root stack's resolved props, the root's box (padding, the width
    /// `minWidth`/`maxWidth` hold, height) and whether rows are mirrored.
    struct Expect: Decodable {
        let structure: String
        let stack: Component.Stack?
        let box: Box?
        let rightToLeft: Bool?
        /// Where a root `Overlay` places its children in a box larger than they need.
        let place: Place?

        /// `start`, `center` or `end`, as `StackPlan.Cross` names them.
        struct Place: Decodable {
            let horizontal: String
            let vertical: String
        }

        /// The root's width around content `content` wide when it is `offered` a width.
        let fits: [Fit]?
        /// A root stack's children's lengths along it, children `bases` long at their own size and
        /// no shorter than `minimums` (0 when left out), when the stack is `available` long.
        let shares: [Share]?
        /// `width` for a root that fills the width of a wider offer (`RenderSnapshotTests` measures
        /// it).
        let fills: String?

        struct Share: Decodable {
            let available: CGFloat
            let bases: [CGFloat]
            let minimums: [CGFloat]?
            /// The children that take the whole stack as their own size, as SwiftUI's text fields,
            /// sliders and progress bars do (`FlexLayout`).
            let filling: [Int]?
            let lengths: [CGFloat]
        }

        struct Fit: Decodable {
            let content: CGFloat
            let offered: CGFloat
            let width: CGFloat
        }

        struct Box: Decodable, Equatable {
            let padding: CGFloat?
            let width: CGFloat?
            let height: CGFloat?
        }
    }

    /// The tree as JSON again, to read the way a render frame carries it.
    struct Tree: Decodable {
        let json: String

        init(from decoder: any Decoder) throws {
            let value = try decoder.singleValueContainer().decode(JSONValue.self)
            json = String(decoding: try JSONEncoder().encode(value), as: UTF8.self)
        }
    }

    var node: RenderNode? {
        RenderFrame(json: #"{"plugin":"p","revision":1,"slots":{"\#(slot)":\#(tree.json)}}"#, icons: generatedIcons)?
            .slots[Slot(rawValue: slot)!] ?? nil
    }
}

/// Any JSON, kept as it is.
private indirect enum JSONValue: Codable {
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case array([JSONValue])
    case object([String: JSONValue])

    init(from decoder: any Decoder) throws {
        let value = try decoder.singleValueContainer()
        if value.decodeNil() {
            self = .null
        } else if let bool = try? value.decode(Bool.self) {
            self = .bool(bool)
        } else if let number = try? value.decode(Double.self) {
            self = .number(number)
        } else if let string = try? value.decode(String.self) {
            self = .string(string)
        } else if let array = try? value.decode([JSONValue].self) {
            self = .array(array)
        } else {
            self = .object(try value.decode([String: JSONValue].self))
        }
    }

    func encode(to encoder: any Encoder) throws {
        var value = encoder.singleValueContainer()
        switch self {
        case .null: try value.encodeNil()
        case .bool(let bool): try value.encode(bool)
        case .number(let number): try value.encode(number)
        case .string(let string): try value.encode(string)
        case .array(let array): try value.encode(array)
        case .object(let object): try value.encode(object)
        }
    }
}

let corpus: [String: CorpusFixture] = {
    let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appendingPathComponent("../../../../../crates/notcho-protocol/tests/fixtures/render-corpus.json").standardized
    let fixtures = try! JSONDecoder().decode([CorpusFixture].self, from: Data(contentsOf: url))
    return Dictionary(uniqueKeysWithValues: fixtures.map { ($0.name, $0) })
}()

private func node(_ name: String) throws -> RenderNode {
    let fixture = try #require(corpus[name], "\(name) is in the corpus")
    return try #require(fixture.node, "\(name) parses")
}

/// The stack plan of a fixture whose root is a `Stack`.
private func plan(_ name: String) throws -> StackPlan {
    let root = try node(name)
    guard case .stack(let stack) = root.component else { throw Missing.stack(name) }
    return StackPlan(stack, children: root.children)
}

private enum Missing: Error {
    case stack(String)
}

private typealias Gap = StackPlan.Gap

/// The gap before each child, `nil` for none.
private func gapsOf(_ plan: StackPlan) -> [Gap?] { plan.entries.map(\.gap) }

/// The component type names of `node` and its descendants, e.g. `Stack(Icon,Text)`.
private func structure(_ node: RenderNode) -> String {
    let label = Mirror(reflecting: node.component).children.first?.label ?? "\(node.component)"
    let type = label.prefix(1).uppercased() + label.dropFirst()
    return node.children.isEmpty ? type : "\(type)(\(node.children.map(structure).joined(separator: ",")))"
}

/// Each tree matches the corpus's renderer-independent expectations (spec §17, renderer parity).
@Test func eachCorpusTreeMeetsItsExpectations() throws {
    for fixture in corpus.values {
        let root = try node(fixture.name)
        #expect(structure(root) == fixture.expect.structure, "\(fixture.name)")
        var stack: Component.Stack?
        if case .stack(let props) = root.component { stack = props }
        #expect(stack == fixture.expect.stack, "\(fixture.name)")
        let box = CorpusFixture.Expect.Box(padding: root.layout.padding, width: root.layout.clampedWidth, height: root.layout.height)
        #expect(box == (fixture.expect.box ?? .init(padding: nil, width: nil, height: nil)), "\(fixture.name)")
        #expect(rightToLeft(language: fixture.locale) == (fixture.expect.rightToLeft ?? false), "\(fixture.name)")
        for share in fixture.expect.shares ?? [] {
            let plan = try plan(fixture.name)
            let minimums = share.minimums ?? share.bases.map { _ in 0 }
            let bases = share.bases.indices.map {
                share.filling?.contains($0) == true ? max(share.bases[$0], share.available) : share.bases[$0]
            }
            let lengths = plan.lengths(bases: bases, minimums: minimums, available: share.available)
            #expect(lengths.children == share.lengths, "\(fixture.name)")
        }
        if let place = fixture.expect.place {
            #expect(
                ["\(root.placement.horizontal)", "\(root.placement.vertical)"] == [place.horizontal, place.vertical], "\(fixture.name)")
        }
        for fit in fixture.expect.fits ?? [] {
            #expect(root.layout.widthBounds.width(content: fit.content, offered: fit.offered) == fit.width, "\(fixture.name)")
        }
    }
}

@Test func everyCorpusTreeParses() throws {
    #expect(corpus.count == 34)
    for name in corpus.keys {
        _ = try node(name)
    }
}

/// What each corpus tree lays out as (spec §10.6), in place of snapshot images: the views draw
/// these plans with SwiftUI stacks, which mirror rows for right-to-left. A stack is as large as
/// its children, as a flex box is; only `between` spreads them, so only it fills its axis.
@Test func eachCorpusStackLaysOutAsTheFlexBoxDoes() throws {
    let fixed = { (length: CGFloat) in Gap(length: length, flexible: false) }
    let plans: [(String, [Gap?], StackPlan.Cross, Bool, Placement)] = [
        ("column-defaults", [nil, nil], .start, false, Placement(.start, .start)),
        ("row-centred", [nil, fixed(6)], .center, false, Placement(.center, .center)),
        (
            "row-between", [nil, Gap(length: 4, flexible: true), Gap(length: 4, flexible: true)], .start, false,
            Placement(.start, .start)
        ),
        ("row-end", [nil], .end, false, Placement(.end, .end)),
        ("column-stretch", [nil, fixed(8), fixed(8)], .center, true, Placement(.start, .start)),
        ("row-grow", [nil, fixed(2)], .start, false, Placement(.center, .start)),
        ("row-spacer", [nil, nil, nil], .start, false, Placement(.end, .start)),
        ("sizes-and-padding", [nil], .start, false, Placement(.start, .start)),
        ("nested-keyed", [nil, fixed(10), fixed(10)], .start, false, Placement(.start, .start)),
        ("row-right-to-left", [nil, fixed(8)], .start, false, Placement(.start, .start)),
    ]
    for (name, gaps, cross, stretches, placement) in plans {
        let plan = try plan(name)
        #expect(gapsOf(plan) == gaps, "\(name)")
        #expect(plan.cross == cross, "\(name)")
        #expect(plan.stretches == stretches, "\(name)")
        #expect(try node(name).placement == placement, "\(name)")
    }
}

/// Justify places the children inside a box larger than they need (a `width`, a stretch, a grow),
/// along the stack; align places them across it.
@Test(arguments: [
    (Component.Stack(direction: .row, align: .end, justify: .center), Placement(.center, .end)),
    (Component.Stack(direction: .column, align: .center, justify: .end), Placement(.center, .end)),
    (Component.Stack(direction: .column, align: .stretch, justify: .between), Placement(.start, .start)),
    (Component.Stack(direction: .row, align: .start, justify: .start), Placement(.start, .start)),
])
func aStackPlacesItsChildrenByJustifyAndAlign(stack: Component.Stack, placement: Placement) {
    #expect(StackPlan.placement(of: stack) == placement)
}

@Test func aNodeThatIsNotAStackOrAnOverlaySitsAtTheStart() throws {
    #expect(try node("list-with-dividers").placement == Placement(.start, .start))
}

/// An `Overlay` places its children by its `align` in its whole box (spec §10.5), as the
/// simulator's one-cell grid does, so a set size larger than they need keeps them there.
@Test(arguments: [
    (Component.Overlay.Align.topStart, Placement(.start, .start)), (.top, Placement(.center, .start)),
    (.topEnd, Placement(.end, .start)), (.start, Placement(.start, .center)), (.center, Placement(.center, .center)),
    (.end, Placement(.end, .center)), (.bottomStart, Placement(.start, .end)), (.bottom, Placement(.center, .end)),
    (.bottomEnd, Placement(.end, .end)),
])
func anOverlayPlacesItsChildrenByItsAlign(align: Component.Overlay.Align, placement: Placement) {
    let json = #"{"plugin":"p","revision":1,"slots":{"expanded":{"type":"Overlay","props":{"align":"\#(align.rawValue)"}}}}"#
    let overlay = RenderFrame(json: json, icons: IconMap())?.slots[.expanded] ?? nil
    #expect(overlay?.placement == placement)
}

/// Children are drawn by their identity, so a change of spacing, justify or grow keeps each one's
/// state (a focused field, a dragged slider).
@Test func entriesAreIdentifiedByTheirChildren() throws {
    let nested = try plan("nested-keyed")
    #expect(nested.entries.map(\.id) == [.key("header"), .position(1), .position(2)])
    #expect(nested.entries.map(\.index) == [0, 1, 2])
}

/// Which children fill the stack's width or height: a growing one along it, every one across it
/// under `align: stretch`.
@Test func growingChildrenFillAlongAndStretchedOnesAcross() throws {
    let row = try plan("row-grow")
    #expect(row.entries.map(\.fillsWidth) == [true, true])
    #expect(row.entries.map(\.fillsHeight) == [false, false])
    let spacer = try plan("row-spacer")
    #expect(spacer.entries.map(\.fillsWidth) == [false, true, false], "a Spacer grows")
    let column = try plan("column-stretch")
    #expect(column.entries.map(\.fillsWidth) == [true, true, true])
    #expect(column.entries.map(\.fillsHeight) == [false, false, false])
    let grownColumn = StackPlan(.init(direction: .column), children: try node("row-grow").children)
    #expect(grownColumn.entries.map(\.fillsHeight) == [true, true])
    #expect(grownColumn.entries.map(\.fillsWidth) == [false, false])
}

/// As in CSS, `align: stretch` leaves a child with its own size across at that size; a growing
/// child grows along whatever its size.
@Test func stretchSkipsAChildSizedAcross() throws {
    let sized = try node("column-controls-fill").children
    let column = StackPlan(.init(align: .stretch), children: sized)
    #expect(column.entries.map(\.fillsWidth) == [true, true, false], "the slider has a width")
    let row = StackPlan(.init(direction: .row, align: .stretch), children: try node("row-fixed-width").children)
    #expect(row.entries.map(\.fillsHeight) == [true, true])
    let tall = try #require(
        RenderFrame(
            json:
                #"{"plugin":"p","revision":1,"slots":{"expanded":{"type":"Stack","props":{},"children":[{"type":"Divider","props":{"height":4,"width":4,"grow":1}}]}}}"#,
            icons: IconMap())?.slots[.expanded] ?? nil
    ).children
    #expect(
        StackPlan(.init(direction: .row, align: .stretch), children: tall).entries.map { [$0.fillsWidth, $0.fillsHeight] } == [
            [true, false]
        ])
    #expect(StackPlan(.init(align: .stretch), children: tall).entries.map { [$0.fillsWidth, $0.fillsHeight] } == [[false, true]])
}

@Test func corpusDirectionsSizesAndPadding() throws {
    guard case .stack(let row) = try node("row-centred").component else { throw Missing.stack("row-centred") }
    #expect(row == .init(direction: .row, spacing: 6, align: .center, justify: .center))
    guard case .stack(let column) = try node("column-defaults").component else { throw Missing.stack("column-defaults") }
    #expect(column.direction == .column)

    let boxed = try node("sizes-and-padding")
    #expect(boxed.layout == Layout(padding: 12, width: 200, height: 40, minWidth: 100, maxWidth: 150))
    #expect(boxed.layout.clampedWidth == 150, "maxWidth holds width")
    #expect(boxed.children[0].layout == Layout(minWidth: 50, maxWidth: 80))
    #expect(boxed.children[0].layout.clampedWidth == nil)

    let grow = try node("row-grow").children.map(\.layout.grow)
    #expect(grow == [1, 2])

    let overlay = try node("overlay-bottom-end")
    #expect(overlay.component == .overlay(.init(align: .bottomEnd)))
    #expect(overlay.children[0].layout == Layout(width: 64, height: 64))
    #expect(overlay.children[0].component == .image(.init(src: "assets/cover.png", radius: 8)))

    let list = try node("list-with-dividers")
    #expect(list.component == .list)
    #expect(list.children.map(\.id) == [.key("a"), .position(1), .key("b")])
    #expect(list.children[1].component == .divider)

    let nested = try node("nested-keyed")
    #expect(nested.id == .key("root"))
    #expect(nested.children.map(\.id) == [.key("header"), .position(1), .position(2)], "the duplicate keys fall back to positions")
    #expect(nested.children[0].children.map(\.id) == [.key("icon"), .key("title")])

    #expect(try node("row-spacer").children[1].component == .spacer(.init(minLength: 8)))
    #expect(rightToLeft(language: corpus["row-right-to-left"]?.locale))
    #expect(!rightToLeft(language: corpus["row-centred"]?.locale))
}

@Test func betweenSpreadsTwoOrMoreChildrenOnly() {
    let one = [RenderNode]((try? node("row-end").children) ?? [])
    #expect(StackPlan(.init(justify: .between), children: one).entries.map(\.gap) == [nil], "between with one child is start")
    #expect(StackPlan(.init(justify: .between), children: []).entries.isEmpty)
    #expect(StackPlan(.init(spacing: 3, justify: .start), children: one).entries.map(\.gap) == [nil], "no gap before the first child")
}

@Test func aZeroGrowDoesNotGrow() throws {
    let still = try #require(
        RenderFrame(
            json:
                #"{"plugin":"p","revision":1,"slots":{"expanded":{"type":"Stack","props":{},"children":[{"type":"Divider","props":{"grow":0}},{"type":"Divider","props":{}}]}}}"#,
            icons: IconMap())?.slots[.expanded] ?? nil)
    #expect(
        StackPlan(.init(justify: .between), children: still.children).entries.map(\.gap) == [
            nil, Gap(length: 0, flexible: true),
        ])
    #expect(
        StackPlan(.init(justify: .between), children: try node("row-grow").children).entries.map(\.gap) == [nil, nil],
        "growing children take the free space, so between spreads nothing")
}

/// `minWidth` and `maxWidth` bound the width only when there is no `width`, which they hold already.
@Test func widthBoundsApplyWithoutAWidth() {
    #expect(Layout(minWidth: 10, maxWidth: 20).widthBounds == WidthBounds(min: 10, max: 20))
    #expect(Layout(width: 15, minWidth: 10, maxWidth: 20).widthBounds == WidthBounds(min: nil, max: nil))
}

/// A bounded box offers its content the width it is offered, held between its bounds; an ideal-size
/// offer (`nil`) passes unchanged.
@Test func aBoundedBoxOffersItsWidthHeldBetweenItsBounds() {
    let bounds = WidthBounds(min: 24, max: 40)
    #expect(bounds.offer(nil) == nil)
    #expect(bounds.offer(10) == 24)
    #expect(bounds.offer(30) == 30)
    #expect(bounds.offer(60) == 40)
    #expect(WidthBounds(min: nil, max: nil).offer(5) == 5)
}

/// A bounded box is as wide as its content within its bounds and narrower when offered less than
/// the content takes, as CSS's shrink-to-fit width: a `maxWidth` caps it but never grows it to the
/// offer (spec §10.6), and `minWidth` wins over a smaller `maxWidth`.
@Test func aBoundedBoxIsSizedByItsContentWithinItsBounds() {
    #expect(WidthBounds(min: nil, max: nil).width(content: 50, offered: 320) == 50)
    #expect(WidthBounds(min: nil, max: nil).width(content: 50, offered: 30) == 50, "an unbounded box is its content's width")
    #expect(WidthBounds(min: 24, max: nil).width(content: 10, offered: 320) == 24)
    #expect(WidthBounds(min: 24, max: nil).width(content: 50, offered: 320) == 50)
    #expect(WidthBounds(min: 24, max: nil).width(content: 50, offered: 30) == 30)
    #expect(WidthBounds(min: 24, max: nil).width(content: 50, offered: nil) == 50)
    #expect(WidthBounds(min: nil, max: 150).width(content: 50, offered: 320) == 50)
    #expect(WidthBounds(min: nil, max: 150).width(content: 50, offered: 100) == 50)
    #expect(WidthBounds(min: nil, max: 150).width(content: 10, offered: 320) == 10)
    #expect(WidthBounds(min: nil, max: 150).width(content: 200, offered: 320) == 150)
    #expect(WidthBounds(min: nil, max: 150).width(content: 200, offered: 100) == 100)
    #expect(WidthBounds(min: 40, max: 20).width(content: 10, offered: 320) == 40)
    #expect(WidthBounds(min: 40, max: 20).width(content: 50, offered: 320) == 40)
    #expect(WidthBounds(min: nil, max: 150).width(content: 50, offered: nil) == 50)
    #expect(WidthBounds(min: nil, max: 40).width(content: 50, offered: nil) == 40)
}

@Test func widthIsHeldBetweenItsBounds() {
    #expect(Layout(width: 10, minWidth: 20).clampedWidth == 20)
    #expect(Layout(width: 30, minWidth: 20, maxWidth: 40).clampedWidth == 30)
    #expect(Layout(width: 50, maxWidth: 40).clampedWidth == 40)
    #expect(Layout(width: 50).clampedWidth == 50)
}

/// A `minWidth` above the `maxWidth` wins, as in CSS, whether the `width` is below, between or above
/// both. The core rejects such a tree (spec §10.6), so only a tree it never sends meets it.
@Test func aMinWidthAboveTheMaxWidthWins() {
    #expect(Layout(width: 10, minWidth: 40, maxWidth: 20).clampedWidth == 40)
    #expect(Layout(width: 30, minWidth: 40, maxWidth: 20).clampedWidth == 40)
    #expect(Layout(width: 50, minWidth: 40, maxWidth: 20).clampedWidth == 40)
}

@Test func aNodeIsSizedByAWidthOrAHeight() {
    #expect(!Layout(padding: 4, minWidth: 10, maxWidth: 20).isSized)
    #expect(Layout(width: 1).isSized)
    #expect(Layout(height: 1).isSized)
}

/// A child's share of the free space: its `grow`, 1 for a `Spacer`, 0 for any other child.
@Test func eachChildGrowsByItsGrow() throws {
    #expect(try plan("row-grow").entries.map(\.grow) == [1, 2])
    #expect(try plan("row-spacer").entries.map(\.grow) == [0, 1, 0])
}

/// The lengths along a stack (spec §10.6), as the simulator's flex box resolves them.
struct StackLengthTests {
    private let row = Component.Stack(direction: .row, spacing: 2)

    private func children(grow: [CGFloat?], maxWidth: [CGFloat?]? = nil) throws -> [RenderNode] {
        let nodes = grow.indices.map { index in
            let props = [grow[index].map { "\"grow\":\($0)" }, maxWidth?[index].map { "\"maxWidth\":\($0)" }]
            return #"{"type":"Divider","props":{\#(props.compactMap { $0 }.joined(separator: ","))}}"#
        }
        let json =
            #"{"plugin":"p","revision":1,"slots":{"expanded":{"type":"Stack","props":{},"children":[\#(nodes.joined(separator: ","))]}}}"#
        return try #require(RenderFrame(json: json, icons: IconMap())?.slots[.expanded] ?? nil).children
    }

    @Test func anIdealOrUnboundedStackDrawsEachChildAtItsOwnSize() throws {
        let plan = StackPlan(row, children: try children(grow: [1, nil]))
        for available in [nil, CGFloat.infinity] {
            let lengths = plan.lengths(bases: [10, 20], minimums: [0, 0], available: available)
            #expect(lengths.children == [10, 20])
            #expect(lengths.gaps == [0, 2])
        }
    }

    @Test func growingChildrenShareTheFreeSpaceByTheirGrow() throws {
        let plan = StackPlan(row, children: try children(grow: [1, nil, 2]))
        #expect(plan.lengths(bases: [10, 5, 20], minimums: [0, 0, 0], available: 99).children == [30, 5, 60])
    }

    /// As in CSS, grows adding up to less than 1 share only that fraction of the free space.
    @Test func growsBelowOneShareOnlyTheirFraction() throws {
        let plan = StackPlan(row, children: try children(grow: [0.25, 0.5]))
        #expect(plan.lengths(bases: [10, 10], minimums: [0, 0], available: 62).children == [20, 30])
    }

    @Test func withRoomAndNothingGrowingEachChildKeepsItsSize() throws {
        let plan = StackPlan(row, children: try children(grow: [nil, nil]))
        #expect(plan.lengths(bases: [10, 20], minimums: [0, 0], available: 100) == ([10, 20], [0, 2]))
        #expect(plan.lengths(bases: [10, 20], minimums: [0, 0], available: 32) == ([10, 20], [0, 2]), "it just fits")
    }

    /// A growing child stops at its `maxWidth`, and the others share what it can't take, as CSS's
    /// flexible lengths freeze it.
    @Test func aGrowingChildStopsAtItsMaximum() throws {
        let plan = StackPlan(row, children: try children(grow: [1, 1, 1], maxWidth: [20, nil, 15]))
        // 100 - 4 of gaps - 30 of bases leaves 66: 22 each, but the first stops at 20 and the third at 15.
        #expect(plan.lengths(bases: [10, 10, 10], minimums: [0, 0, 0], available: 100).children == [20, 61, 15])
        let all = StackPlan(row, children: try children(grow: [1, 1], maxWidth: [20, 15]))
        #expect(all.lengths(bases: [10, 10], minimums: [0, 0], available: 100).children == [20, 15], "the rest stays free")
    }

    /// Once one stops, grows below 1 share no more than their fraction of the first free space.
    @Test func growsBelowOneKeepTheirFractionAfterOneStops() throws {
        let plan = StackPlan(row, children: try children(grow: [0.5, 0.25], maxWidth: [12, nil]))
        #expect(plan.lengths(bases: [10, 10], minimums: [0, 0], available: 62).children == [12, 20])
    }

    /// `maxWidth` bounds a column's children across it, not along.
    @Test func aColumnsChildrenGrowPastTheirMaxWidth() throws {
        let plan = StackPlan(.init(spacing: 2), children: try children(grow: [1, 1], maxWidth: [20, nil]))
        #expect(plan.lengths(bases: [10, 10], minimums: [0, 0], available: 100).children == [49, 49])
    }

    /// `between` with nothing growing shares the free space among its gaps, each at least `spacing`.
    @Test func betweenSharesTheFreeSpaceAmongItsGaps() throws {
        let plan = StackPlan(.init(direction: .row, spacing: 2, justify: .between), children: try children(grow: [nil, nil, nil]))
        #expect(plan.lengths(bases: [10, 10, 10], minimums: [0, 0, 0], available: 50) == ([10, 10, 10], [0, 10, 10]))
        #expect(plan.lengths(bases: [10, 10, 10], minimums: [0, 0, 0], available: nil) == ([10, 10, 10], [0, 2, 2]))
    }

    /// Short of space, each child gives up a share of the overflow in proportion to its size.
    @Test func shortOfSpaceChildrenShrinkInProportionToTheirSize() throws {
        let plan = StackPlan(row, children: try children(grow: [nil, 1]))
        #expect(plan.lengths(bases: [40, 80], minimums: [0, 0], available: 62).children == [20, 40])
    }

    /// A child never shrinks below its minimum; the others give up what it can't.
    @Test func aShrinkingChildStopsAtItsMinimum() throws {
        let plan = StackPlan(.init(direction: .row), children: try children(grow: [nil, nil, nil]))
        #expect(plan.lengths(bases: [40, 40, 40], minimums: [30, 0, 0], available: 90).children == [30, 30, 30])
        #expect(plan.lengths(bases: [40, 40, 40], minimums: [35, 30, 0], available: 75).children == [35, 30, 10])
        #expect(plan.lengths(bases: [40, 40], minimums: [40, 40], available: 10).children == [40, 40], "it overflows")
    }

    @Test func childrenOfNoSizeStayEmptyWhenShort() throws {
        let plan = StackPlan(row, children: try children(grow: [nil, nil]))
        #expect(plan.lengths(bases: [0, 0], minimums: [0, 0], available: 1).children == [0, 0])
    }
}
