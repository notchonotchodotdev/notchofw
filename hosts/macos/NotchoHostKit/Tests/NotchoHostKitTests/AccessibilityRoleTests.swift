import Foundation
import SwiftUI
import Testing

@testable import NotchoHostKit
@testable import NotchoViews

// The accessibility role, state and value (spec §19): what VoiceOver is told of a node besides what
// it reads. Whether VoiceOver says it on a real Mac is a manual check.

/// `node` (JSON) as the expanded slot's tree.
private func tree(_ node: String) throws -> RenderNode {
    let frame = RenderFrame(json: #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":\#(node)}}"#, icons: generatedIcons)
    return try #require(frame?.slots[.expanded] ?? nil)
}

/// A `Stack` with `props` (JSON object members).
private func described(_ props: String) throws -> AccessibilityDescription? {
    try tree(#"{"type":"Stack","props":{\#(props)}}"#).accessibilityDescription
}

@Test func aNodeWithoutRoleStateOrValueDescribesNothing() throws {
    #expect(try described("") == nil)
    #expect(try described(#""accessibilityState":{}"#) == nil)
}

@Test func theRoleStateAndValueAreRead() throws {
    let description = try described(
        #""accessibilityRole":"tab","accessibilityState":{"selected":true,"disabled":true},"accessibilityValue":"2 of 3""#)
    #expect(description == AccessibilityDescription(role: .tab, selected: true, dimmed: true, value: "2 of 3"))
    #expect(
        try described(#""accessibilityValue":"Half""#) == AccessibilityDescription(role: nil, selected: false, dimmed: false, value: "Half")
    )
    #expect(
        try described(#""accessibilityState":{"selected":false}"#)
            == AccessibilityDescription(role: nil, selected: false, dimmed: false, value: nil))
}

@Test func everyRoleIsRead() throws {
    let roles: [String: AccessibilityRole] = [
        "button": .button, "checkbox": .checkbox, "radio": .radio, "tab": .tab, "link": .link, "header": .header,
        "image": .image, "progressbar": .progressbar, "adjustable": .adjustable, "alert": .alert,
    ]
    for (name, role) in roles {
        #expect(try described(#""accessibilityRole":"\#(name)""#)?.role == role, "\(name)")
    }
}

@Test func checkedIsReadOnlyOnACheckboxOrARadio() throws {
    for role in ["checkbox", "radio"] {
        #expect(try described(#""accessibilityRole":"\#(role)","accessibilityState":{"checked":true}"#)?.selected == true, "\(role)")
        #expect(try described(#""accessibilityRole":"\#(role)","accessibilityState":{"checked":false}"#)?.selected == false)
    }
    for role in ["button", "tab", "link"] {
        #expect(try described(#""accessibilityRole":"\#(role)","accessibilityState":{"checked":true}"#)?.selected == false, "\(role)")
    }
    #expect(try described(#""accessibilityState":{"checked":true}"#)?.selected == false, "no role")
}

@Test func accessibilityHiddenWinsOverTheRole() throws {
    #expect(
        try described(
            #""accessibilityHidden":true,"accessibilityRole":"button","accessibilityState":{"selected":true},"accessibilityValue":"x""#)
            == nil)
}

@Test func disabledDimsANodeButAControlReadsItsOwnState() throws {
    // SwiftUI reads only a disabled view as dimmed, so on a control it would stop input too.
    let button = try tree(#"{"type":"Button","props":{"label":"Go","accessibilityState":{"disabled":true}},"handlers":{"onPress":"1"}}"#)
    #expect(button.accessibilityDescription?.dimmed == false)
    #expect(button.isEnabled)
    #expect(try described(#""accessibilityState":{"disabled":false}"#)?.dimmed == false)
}

@Test func eachRoleMapsToItsVoiceOverTrait() {
    let traits: [AccessibilityRole: AccessibilityTraits] = [
        .button: .isButton, .checkbox: .isToggle, .radio: .isButton, .tab: .isButton, .link: .isLink, .header: .isHeader,
        .image: .isImage, .progressbar: .updatesFrequently, .adjustable: [], .alert: [],
    ]
    for (role, trait) in traits {
        #expect(AccessibilityDescription(role: role, selected: false, dimmed: false, value: nil).traits == trait, "\(role)")
    }
    #expect(AccessibilityDescription(role: .tab, selected: true, dimmed: false, value: nil).traits == [.isButton, .isSelected])
    #expect(AccessibilityDescription(role: nil, selected: true, dimmed: false, value: nil).traits == .isSelected)
    #expect(AccessibilityDescription(role: nil, selected: false, dimmed: false, value: nil).traits == [])
}
