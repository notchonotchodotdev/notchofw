import Foundation
import Testing

@testable import NotchoHostKit

/// `node` (JSON) as the expanded slot's tree.
private func tree(_ node: String) throws -> RenderNode {
    let frame = RenderFrame(json: #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":\#(node)}}"#, icons: generatedIcons)
    return try #require(frame?.slots[.expanded] ?? nil)
}

/// A node of `type` with `props` (JSON object members) and `rest` (more node members).
private func node(_ type: String, _ props: String = "", _ rest: String = "") -> String {
    #"{"type":"\#(type)","props":{\#(props)}\#(rest.isEmpty ? "" : ",")\#(rest)}"#
}

private func stack(_ children: String...) -> String {
    node("Stack", "", #""children":[\#(children.joined(separator: ","))]"#)
}

private let english = TextFormatter(locale: Locale(identifier: "en_US"), timeZone: .gmt)
private let now = Date(timeIntervalSince1970: 1_000)

private func spoken(_ json: String) throws -> String? {
    try tree(json).spokenText(english, now: now)
}

// MARK: Spoken text

@Test func anAccessibilityLabelIsReadInsteadOfTheContent() throws {
    #expect(try spoken(node("Button", #""label":"Go","accessibilityLabel":"Start""#)) == "Start")
    #expect(
        try spoken(
            stack(node("Text", #""value":"A""#)).replacingOccurrences(of: #""props":{}"#, with: #""props":{"accessibilityLabel":"All"}"#))
            == "All")
}

@Test func aMissingLabelFallsBackToTheTextContent() throws {
    #expect(try spoken(node("Text", #""value":"Hi""#)) == "Hi")
    #expect(try spoken(node("Text", #""format":{"number":{"value":3}}"#)) == "3")
    #expect(try spoken(node("DateText", #""date":934100,"style":"timer""#)) == "1:05")
    #expect(try spoken(node("Button", #""label":"Go""#)) == "Go")
    #expect(try spoken(node("Toggle", #""label":"Wi-Fi","value":true"#)) == "Wi-Fi")
    #expect(try spoken(node("TextField", #""value":"","placeholder":"Search""#)) == "Search")
}

@Test func aContainerReadsItsChildrenInTreeOrder() throws {
    let compact = stack(
        node("Text", #""value":"Focus""#), node("Icon", #""name":"timer""#), node("Text", #""value":"12 minutes remaining""#))
    #expect(try spoken(compact) == "Focus, 12 minutes remaining")
}

@Test func anAccessibilityHiddenSubtreeIsNotRead() throws {
    #expect(try spoken(node("Text", #""value":"Hi","accessibilityHidden":true"#)) == nil)
    let hidden = stack(node("Text", #""value":"A""#)).replacingOccurrences(
        of: #""props":{}"#, with: #""props":{"accessibilityHidden":true}"#)
    #expect(try spoken(stack(hidden, node("Text", #""value":"B""#))) == "B")
}

@Test func aNodeWithNothingToReadHasNoText() throws {
    #expect(try spoken(node("Divider")) == nil)
    #expect(try spoken(node("Icon", #""name":"timer""#)) == nil)
    #expect(try spoken(node("Button", #""icon":"timer""#)) == nil, "an icon-only button needs its accessibilityLabel")
    #expect(try spoken(node("Slider", #""value":1,"min":0,"max":2"#)) == nil)
    #expect(try spoken(node("TextField", #""value":"typed""#)) == nil, "the value is read as the field's value")
    #expect(try spoken(stack()) == nil)
}

@Test func theCompactSlotsAreReadAsOneElement() throws {
    let focus = try tree(node("Text", #""value":"Focus""#))
    let left = try tree(node("Text", #""value":"12 minutes remaining""#))
    let icon = try tree(node("Icon", #""name":"timer""#))
    #expect(RenderNode.compactSummary(focus, left, english, now: now) == "Focus, 12 minutes remaining")
    #expect(RenderNode.compactSummary(nil, left, english, now: now) == "12 minutes remaining")
    #expect(RenderNode.compactSummary(focus, icon, english, now: now) == "Focus")
    #expect(RenderNode.compactSummary(nil, nil, english, now: now) == nil)
}

// MARK: Focus order

private let press = #""handlers":{"onPress":"1"}"#
private let change = #""handlers":{"onChange":"2"}"#

@Test func focusMovesBetweenEnabledVisibleControlsInTreeOrder() throws {
    let hidden = stack(node("Button", #""label":"H""#, press)).replacingOccurrences(
        of: #""props":{}"#, with: #""props":{"accessibilityHidden":true}"#)
    let panel = try tree(
        stack(
            node("Text", #""value":"Title""#),
            node("Button", #""label":"Off""#),
            stack(node("Toggle", #""label":"T","value":true"#, change), hidden),
            node("Button", #""label":"Go""#, #""key":"go","# + press),
            node("Slider", #""value":1,"min":0,"max":2"#, change),
            node("TextField", #""value":"""#, change)))
    #expect(panel.focusOrder == [[.position(2), .position(0)], [.key("go")], [.position(4)], [.position(5)]])
    #expect(try tree(node("Button", #""label":"Go""#, press)).focusOrder == [[]], "the root itself")
}

@Test func tabWrapsAroundTheControlsAndShiftTabGoesBack() throws {
    let panel = try tree(stack(node("Button", "", press), node("Text", #""value":"x""#), node("Button", "", press)))
    let (first, last): ([RenderNode.Identity], [RenderNode.Identity]) = ([.position(0)], [.position(2)])
    #expect(panel.nextFocus(after: nil, backward: false) == first)
    #expect(panel.nextFocus(after: first, backward: false) == last)
    #expect(panel.nextFocus(after: last, backward: false) == first)
    #expect(panel.nextFocus(after: nil, backward: true) == last)
    #expect(panel.nextFocus(after: last, backward: true) == first)
    #expect(panel.nextFocus(after: first, backward: true) == last)
    #expect(panel.nextFocus(after: [.key("gone")], backward: false) == first, "focus on a control the tree dropped starts over")
    #expect(panel.nextFocus(after: [.key("gone")], backward: true) == last)
    #expect(try tree(node("Text", #""value":"x""#)).nextFocus(after: nil, backward: false) == nil)
    let three = try tree(stack(node("Button", "", press), node("Button", "", press), node("Button", "", press)))
    #expect(three.nextFocus(after: [.position(1)], backward: true) == [.position(0)])
    #expect(three.nextFocus(after: [.position(1)], backward: false) == [.position(2)])
}
