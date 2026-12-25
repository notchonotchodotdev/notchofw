import Foundation
import Testing

@testable import NotchoHostKit

// `Pressable` (spec §10.5): an interactive container. Its view draws it; what it sends, whether it
// is enabled and focusable, and its highlight are decided here.

/// `node` (JSON) as the expanded slot's tree.
private func tree(_ node: String) throws -> RenderNode {
    let frame = RenderFrame(json: #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":\#(node)}}"#, icons: generatedIcons)
    return try #require(frame?.slots[.expanded] ?? nil)
}

/// A `Pressable` with `props` (JSON object members), `onPress` when given, and `children`.
private func pressable(props: String = "", onPress: String? = "1.1", _ children: String...) -> String {
    let handlers = onPress.map { #","handlers":{"onPress":"\#($0)"}"# } ?? ""
    return #"{"type":"Pressable","props":{\#(props)}\#(handlers),"children":[\#(children.joined(separator: ","))]}"#
}

private let text = #"{"type":"Text","props":{"value":"Focus"}}"#
private let button = #"{"type":"Button","props":{"label":"Go"},"handlers":{"onPress":"1.5"}}"#

@Test func aPressableReadsItsDisabledPropAndChildren() throws {
    let node = try tree(pressable(props: #""accessibilityLabel":"Focus mode""#, text))
    #expect(node.component == .pressable(Component.Pressable()))
    #expect(node.accessibilityLabel == "Focus mode")
    #expect(node.children.count == 1)
    #expect(try tree(pressable(props: #""disabled":true"#)).component == .pressable(Component.Pressable(disabled: true)))
    #expect(try tree(pressable()).children.isEmpty, "empty children are allowed")
}

@Test func aPressSendsOnPressWithNoValueAtTheTreesRevision() throws {
    #expect(try tree(pressable(text)).press(revision: 4) == HostEvents.uiEvent(revision: 4, handler: "1.1", value: .none))
}

@Test func aDisabledPressableOrOneWithoutOnPressSendsNothingAndIsDimmed() throws {
    let disabled = try tree(pressable(props: #""disabled":true"#, text))
    #expect(!disabled.isEnabled, "SwiftUI's disabled state, which VoiceOver reads as dimmed")
    #expect(disabled.press(revision: 1) == nil)
    let handless = try tree(pressable(onPress: nil, text))
    #expect(!handless.isEnabled)
    #expect(handless.press(revision: 1) == nil)
    #expect(try tree(pressable(text)).isEnabled)
}

@Test func enabledPressablesAreInTheTabOrderNestedOnesAndButtonsInsideToo() throws {
    let panel = try tree(pressable(pressable(onPress: "1.2", text), button, pressable(props: #""disabled":true"#, onPress: "1.3")))
    // Space and Return press the focused one only (`PressableView`), so the innermost focused wins.
    #expect(panel.focusOrder == [[], [.position(0)], [.position(1)]])
}

@Test func theHostsHighlightIsAnOpacityLikeTheSimulators() {
    #expect(Component.Pressable.highlight(hovered: false, pressed: false, enabled: true) == 1)
    #expect(Component.Pressable.highlight(hovered: true, pressed: false, enabled: true) == 0.8)
    #expect(Component.Pressable.highlight(hovered: true, pressed: true, enabled: true) == 0.6)
    #expect(Component.Pressable.highlight(hovered: false, pressed: true, enabled: true) == 0.6)
    #expect(Component.Pressable.highlight(hovered: true, pressed: true, enabled: false) == 1, "a disabled one never highlights")
}
