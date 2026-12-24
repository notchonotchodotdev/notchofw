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

@Test func theSameEventIsAlwaysTheSameText() {
    #expect(HostEvents.clipboardText(requestId: 7, text: "a") == #"{"type":"clipboardText","value":{"requestId":7,"text":"a"}}"#)
}
