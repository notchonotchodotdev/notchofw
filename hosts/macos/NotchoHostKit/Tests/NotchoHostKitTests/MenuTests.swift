import Foundation
import Testing

@testable import NotchoHostKit

// `Menu` and `MenuItem` (spec §10.5): a button that opens a native menu of its items. Its view
// draws it with SwiftUI's `Menu` (an `NSMenu`, which keeps itself on screen and takes the keyboard
// and VoiceOver); what an item sends, and whether the menu opens, are decided here.

private let english = TextFormatter(locale: Locale(identifier: "en_US"), timeZone: .gmt)

/// `node` (JSON) as the expanded slot's tree.
private func tree(_ node: String) throws -> RenderNode {
    let frame = RenderFrame(json: #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":\#(node)}}"#, icons: generatedIcons)
    return try #require(frame?.slots[.expanded] ?? nil)
}

/// A `Menu` with `props` (JSON object members) and `items`.
private func menu(props: String = #""label":"More""#, _ items: String...) -> String {
    #"{"type":"Menu","props":{\#(props)},"children":[\#(items.joined(separator: ","))]}"#
}

/// A `MenuItem` with `props` (JSON object members) and `onSelect` when given.
private func item(_ props: String = #""label":"Copy""#, onSelect: String? = "1.1") -> String {
    let handlers = onSelect.map { #","handlers":{"onSelect":"\#($0)"}"# } ?? ""
    return #"{"type":"MenuItem","props":{\#(props)}\#(handlers)}"#
}

@Test func aMenuReadsItsTriggerAndItsItems() throws {
    let node = try tree(
        menu(
            props: #""label":"More","icon":"more-horizontal""#, item(#""label":"Delete","icon":"trash","destructive":true,"disabled":true"#)
        ))
    #expect(node.component == .menu(Component.Menu(label: "More", symbol: "ellipsis")))
    #expect(
        node.children.first?.component == .menuItem(Component.MenuItem(label: "Delete", symbol: "trash", destructive: true, disabled: true))
    )
    #expect(try tree(item()).component == .menuItem(Component.MenuItem(label: "Copy")))
    #expect(try tree(menu()).children.isEmpty, "an empty menu")
}

@Test func choosingAnItemSendsOnSelectWithNoValueAtTheTreesRevision() throws {
    #expect(try tree(item()).press(revision: 4) == HostEvents.uiEvent(revision: 4, handler: "1.1", value: .none))
    #expect(try tree(item(#""label":"Copy","disabled":true"#)).press(revision: 4) == nil, "a disabled item")
    #expect(try tree(item(onSelect: nil)).press(revision: 4) == nil, "an item without onSelect")
}

@Test func aMenuOpensOnlyWithAnItemToChoose() throws {
    #expect(try tree(menu(item())).isEnabled)
    #expect(try !tree(menu()).isEnabled, "an empty menu is dimmed and out of the Tab order")
    #expect(try !tree(menu(item(onSelect: nil))).isEnabled)
    #expect(try !tree(menu(item(#""label":"Copy","disabled":true"#))).isEnabled)
}

@Test func aMenuIsReadByItsLabelAndIsInTheTabOrderWithoutItsItems() throws {
    let node = try tree(menu(item()))
    #expect(node.isControl)
    #expect(node.spokenText(english, now: Date()) == "More")
    #expect(node.children[0].spokenText(english, now: Date()) == "Copy")
    #expect(!node.children[0].isControl, "its items are in its popup, which the menu's own keys move through")
    #expect(node.focusOrder == [[]])
    let icon = try tree(menu(props: #""icon":"more-horizontal","accessibilityLabel":"Actions""#, item()))
    #expect(icon.spokenText(english, now: Date()) == "Actions")
}
