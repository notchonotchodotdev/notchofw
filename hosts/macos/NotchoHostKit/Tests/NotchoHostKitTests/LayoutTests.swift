import Foundation
import Testing

@testable import NotchoHostKit

/// One tree of the shared layout corpus (spec §17), with the slot it is drawn in and, for a
/// right-to-left case, the locale.
private struct Fixture: Decodable {
    let name: String
    let slot: String
    let locale: String?
    let tree: Tree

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

private let corpus: [String: Fixture] = {
    let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("Fixtures/layout-corpus.json")
    let fixtures = try! JSONDecoder().decode([Fixture].self, from: Data(contentsOf: url))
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

private let edge = StackPlan.Item.gap(0, flexible: true)

@Test func everyCorpusTreeParses() throws {
    #expect(corpus.count == 12)
    for name in corpus.keys {
        _ = try node(name)
    }
}

/// What each corpus tree lays out as (spec §10.6), in place of snapshot images: the views draw
/// these plans with SwiftUI stacks, which mirror rows for right-to-left.
@Test func eachCorpusStackLaysOutAsTheFlexBoxDoes() throws {
    let plans: [(String, [StackPlan.Item], StackPlan.Cross, Bool)] = [
        ("column-defaults", [.child(0), .child(1), edge], .start, false),
        ("row-centred", [edge, .child(0), .gap(6, flexible: false), .child(1), edge], .center, false),
        ("row-between", [.child(0), .gap(4, flexible: true), .child(1), .gap(4, flexible: true), .child(2)], .start, false),
        ("row-end", [edge, .child(0)], .end, false),
        ("column-stretch", [.child(0), .gap(8, flexible: false), .child(1), .gap(8, flexible: false), .child(2), edge], .center, true),
        ("row-grow", [.child(0), .gap(2, flexible: false), .child(1)], .start, false),
        ("row-spacer", [.child(0), .child(1), .child(2)], .start, false),
        ("sizes-and-padding", [.child(0), edge], .start, false),
        ("nested-keyed", [.child(0), .gap(10, flexible: false), .child(1), .gap(10, flexible: false), .child(2), edge], .start, false),
        ("row-right-to-left", [.child(0), .gap(8, flexible: false), .child(1), edge], .start, false),
    ]
    for (name, items, cross, stretches) in plans {
        let plan = try plan(name)
        #expect(plan.items == items, "\(name)")
        #expect(plan.cross == cross, "\(name)")
        #expect(plan.stretches == stretches, "\(name)")
    }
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

@Test func justifyPlacesOneChildOrNone() {
    let one = [RenderNode]((try? node("row-end").children) ?? [])
    #expect(StackPlan(.init(justify: .between), children: one).items == [.child(0), edge], "between with one child is start")
    #expect(StackPlan(.init(justify: .between), children: []).items == [edge])
    #expect(StackPlan(.init(justify: .center), children: []).items == [edge, edge])
    #expect(StackPlan(.init(spacing: 3, justify: .start), children: one).items == [.child(0), edge], "no gap before the first child")
}

@Test func aZeroGrowDoesNotGrow() throws {
    let still = try #require(
        RenderFrame(
            json:
                #"{"plugin":"p","revision":1,"slots":{"expanded":{"type":"Stack","props":{},"children":[{"type":"Divider","props":{"grow":0}}]}}}"#,
            icons: IconMap())?.slots[.expanded] ?? nil)
    #expect(StackPlan(.init(justify: .end), children: still.children).items == [edge, .child(0)])
    #expect(
        StackPlan(.init(justify: .end), children: try node("row-grow").children).items == [.child(0), .child(1)],
        "growing children take the free space")
}

@Test func widthIsHeldBetweenItsBounds() {
    #expect(Layout(width: 10, minWidth: 20).clampedWidth == 20)
    #expect(Layout(width: 30, minWidth: 20, maxWidth: 40).clampedWidth == 30)
    #expect(Layout(width: 50, maxWidth: 40).clampedWidth == 40)
    #expect(Layout(width: 50).clampedWidth == 50)
}
