import CoreGraphics
import Foundation
import Testing

@testable import NotchoHostKit

/// The JSON a host event decodes back to, for comparing without caring about key order.
private func decoded(_ json: String) -> NSDictionary? {
    try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? NSDictionary
}

@Test func clipboardTextCarriesTheRequestAndTheText() {
    let event = decoded(HostEvents.clipboardText(requestId: 7, text: "hi \"there\"\n"))
    #expect(event == ["type": "clipboardText", "value": ["requestId": 7, "text": "hi \"there\"\n"]])
}

@Test func anEmptyPasteboardIsANullText() {
    let event = decoded(HostEvents.clipboardText(requestId: 1, text: nil))
    #expect(event == ["type": "clipboardText", "value": ["requestId": 1, "text": NSNull()]])
}

@Test func aPermissionDecisionNamesWhatWasGranted() {
    let event = decoded(HostEvents.permissionDecision(requestId: 3, granted: ["storage", "openUrl"]))
    #expect(event == ["type": "permissionDecision", "value": ["requestId": 3, "granted": ["storage", "openUrl"]]])
}

@Test func grantingNothingIsAnEmptyList() {
    let event = decoded(HostEvents.permissionDecision(requestId: 4, granted: []))
    #expect(event == ["type": "permissionDecision", "value": ["requestId": 4, "granted": [String]()]])
}

@Test func aDeclinedPromptNamesItsRequest() {
    let event = decoded(HostEvents.permissionCancelled(requestId: 5))
    #expect(event == ["type": "permissionCancelled", "value": ["requestId": 5]])
}

@Test func aPageDotNamesItsPage() {
    let event = decoded(HostEvents.selectPage(plugin: "com.example.b"))
    #expect(event == ["type": "selectPage", "value": ["plugin": "com.example.b"]])
}

@Test func theSameEventIsAlwaysTheSameText() {
    #expect(HostEvents.clipboardText(requestId: 7, text: "a") == #"{"type":"clipboardText","value":{"requestId":7,"text":"a"}}"#)
}

@Test func pointerEventsNameTheirDisplayAndKind() {
    #expect(
        decoded(HostEvents.pointer(display: "B", .move(CGPoint(x: 1.5, y: 2))))
            == ["type": "pointer", "value": ["display": "B", "kind": ["type": "move", "value": ["x": 1.5, "y": 2]]]])
    #expect(
        decoded(HostEvents.pointer(display: "B", .click(CGPoint(x: 3, y: 4))))
            == ["type": "pointer", "value": ["display": "B", "kind": ["type": "click", "value": ["x": 3, "y": 4]]]])
    for (kind, type) in [(PointerKind.enter, "enter"), (.exit, "exit"), (.clickOutside, "clickOutside")] {
        #expect(decoded(HostEvents.pointer(display: "B", kind)) == ["type": "pointer", "value": ["display": "B", "kind": ["type": type]]])
    }
}
