import Carbon.HIToolbox
import Foundation
import Testing

@testable import NotchoHostKit

/// A state frame of `display` in `type`, focused or not, as the core writes it.
private func state(_ display: String, _ type: String, focused: Bool = false, seq: UInt64 = 1) -> Frame {
    let value =
        ["expanding", "expanded"].contains(type) ? #","value":{"openedBy":"user","focused":\#(focused)}"# : ""
    let json = """
        {"seq":\(seq),"state":{"type":"\(type)"\(value)},"display":"\(display)",\
        "frame":{"x":0,"y":0,"width":200,"height":32},"animation":{"type":"none"},\
        "appearance":{"cornerRadius":{"compact":{"top":0,"bottom":14},"expanded":{"top":0,"bottom":32}}}}
        """
    return Frame(state: json)!
}

/// The panels' key status changes and the host events sent, in one log.
@MainActor
private final class Recorder: KeyPanels {
    var log: [String] = []

    func makeKey(display: String) { log.append("\(display) key") }
    func resignKey(display: String) { log.append("\(display) resigns") }
}

@MainActor
private func keyboard() -> (Keyboard, Recorder) {
    let recorder = Recorder()
    let keyboard = Keyboard(panels: recorder, send: { recorder.log.append($0) })
    return (keyboard, recorder)
}

@MainActor @Test func aFocusedOpenPanelBecomesKeyAndCollapsingGivesTheKeyboardBack() {
    let (keyboard, recorder) = keyboard()
    keyboard.present(state("A", "expanding", focused: true))
    keyboard.present(state("A", "expanded", focused: true, seq: 2))
    #expect(recorder.log == ["A key"], "once")
    keyboard.present(state("A", "collapsing", seq: 3))
    keyboard.present(state("A", "idle", seq: 4))
    #expect(recorder.log == ["A key", "A resigns"])
}

@MainActor @Test func aHoverOpenedPanelLeavesTheKeyboardAlone() {
    let (keyboard, recorder) = keyboard()
    keyboard.present(state("A", "peek"))
    keyboard.present(state("A", "expanded", focused: false, seq: 2))
    keyboard.present(state("A", "hidden", seq: 3))
    #expect(recorder.log.isEmpty)
}

@MainActor @Test func eachDisplaysPanelHasItsOwnKeyStatus() {
    let (keyboard, recorder) = keyboard()
    keyboard.present(state("A", "expanded", focused: true))
    keyboard.present(state("B", "idle"))
    keyboard.present(state("B", "expanded", focused: true, seq: 2))
    keyboard.present(state("A", "idle", seq: 2))
    #expect(recorder.log == ["A key", "B key", "A resigns"])
}

@MainActor @Test func renderAndUnreadableFramesAreIgnored() {
    let (keyboard, recorder) = keyboard()
    keyboard.present(Frame(stream: .render(plugin: "p"), seq: 1, json: state("A", "expanded", focused: true).json))
    keyboard.present(Frame(stream: .state(display: "A"), seq: 1, json: #"{"seq":1,"display":"A"}"#))
    #expect(recorder.log.isEmpty)
}

@MainActor @Test func anotherAppTakingTheKeyboardIsFocusLostOnce() {
    let (keyboard, recorder) = keyboard()
    keyboard.present(state("A", "expanded", focused: true))
    keyboard.resignedKey(display: "A")
    keyboard.resignedKey(display: "A")
    keyboard.resignedKey(display: "B")
    #expect(recorder.log == ["A key", #"{"type":"focus","value":false}"#])
    keyboard.present(state("A", "idle", seq: 2))
    #expect(recorder.log.count == 2, "already given back")
    #expect(!keyboard.pressed(.escape, modifiers: [], display: "A"), "no longer the key panel")
}

@MainActor @Test func keysOfTheKeyPanelGoToTheCoreExceptTab() {
    let (keyboard, recorder) = keyboard()
    keyboard.present(state("A", "expanded", focused: true))
    #expect(keyboard.pressed(.escape, modifiers: [], display: "A"))
    #expect(keyboard.pressed(.character("n"), modifiers: [.command, .shift], display: "A"))
    #expect(!keyboard.pressed(.tab, modifiers: [], display: "A"), "focus moves between controls")
    #expect(!keyboard.pressed(.left, modifiers: [], display: "B"), "not the key panel")
    #expect(
        recorder.log.dropFirst() == [
            #"{"type":"key","value":{"key":{"type":"escape"},"modifiers":{"command":false,"control":false,"option":false,"shift":false}}}"#,
            #"{"type":"key","value":{"key":{"type":"character","value":"n"},"modifiers":{"command":true,"control":false,"option":false,"shift":true}}}"#,
        ])
}

@Test func everyKeyTheCoreKnowsEncodes() {
    let keys: [(HostKey, String)] = [
        (.escape, #"{"type":"escape"}"#), (.return, #"{"type":"return"}"#), (.tab, #"{"type":"tab"}"#),
        (.left, #"{"type":"left"}"#), (.right, #"{"type":"right"}"#), (.character("é"), #"{"type":"character","value":"é"}"#),
        (.function(12), #"{"type":"function","value":12}"#),
    ]
    for (key, json) in keys {
        #expect(
            HostEvents.key(key, modifiers: [.option])
                == #"{"type":"key","value":{"key":\#(json),"modifiers":{"command":false,"control":false,"option":true,"shift":false}}}"#)
    }
}

@Test func aKeyPressReadsAsTheKeyTheCoreKnows() {
    #expect(HostKey(keyCode: UInt16(kVK_Escape), characters: "\u{1B}") == .escape)
    #expect(HostKey(keyCode: UInt16(kVK_Return), characters: "\r") == .return)
    #expect(HostKey(keyCode: UInt16(kVK_ANSI_KeypadEnter), characters: "\u{3}") == .return)
    #expect(HostKey(keyCode: UInt16(kVK_Tab), characters: "\t") == .tab)
    #expect(HostKey(keyCode: UInt16(kVK_LeftArrow), characters: "\u{F702}") == .left)
    #expect(HostKey(keyCode: UInt16(kVK_RightArrow), characters: "\u{F703}") == .right)
    #expect(HostKey(keyCode: UInt16(kVK_F1), characters: "\u{F704}") == .function(1))
    #expect(HostKey(keyCode: UInt16(kVK_F20), characters: "\u{F717}") == .function(20))
    #expect(HostKey(keyCode: UInt16(kVK_ANSI_N), characters: "n") == .character("n"))
    #expect(HostKey(keyCode: UInt16(kVK_ANSI_E), characters: "é") == .character("é"), "what was typed, not the key")
    #expect(HostKey(keyCode: UInt16(kVK_UpArrow), characters: "\u{F700}") == nil, "a key the core doesn't know")
    #expect(HostKey(keyCode: UInt16(kVK_Delete), characters: "\u{7F}") == nil, "a control character")
    #expect(HostKey(keyCode: UInt16(kVK_ANSI_E), characters: "") == nil, "a dead key")
    #expect(HostKey(keyCode: UInt16(kVK_ANSI_E), characters: nil) == nil)
}

@Test func theFocusAndAppearanceEventsAreTheProtocols() {
    #expect(HostEvents.focus(true) == #"{"type":"focus","value":true}"#)
    #expect(
        HostEvents.appearanceChanged(
            reduceMotion: true, increaseContrast: false, locale: "ar-EG", rightToLeft: true, languages: ["ar-EG", "en"], dark: true)
            == #"{"type":"appearanceChanged","value":{"colorScheme":"dark","increaseContrast":false,"languages":["ar-EG","en"],"locale":"ar-EG","reduceMotion":true,"rightToLeft":true}}"#
    )
    #expect(
        HostEvents.appearanceChanged(
            reduceMotion: false, increaseContrast: true, locale: "en-CA", rightToLeft: false, languages: [], dark: false)
            == #"{"type":"appearanceChanged","value":{"colorScheme":"light","increaseContrast":true,"languages":[],"locale":"en-CA","reduceMotion":false,"rightToLeft":false}}"#
    )
}

@Test func aStateFrameSaysWhetherThePanelIsOpenAndFocused() throws {
    let open = try #require(StateFrame(json: state("A", "expanded", focused: true).json))
    #expect(open.isOpen && open.focused)
    let opening = try #require(StateFrame(json: state("A", "expanding", focused: false).json))
    #expect(opening.isOpen && !opening.focused)
    for type in ["hidden", "idle", "peek", "collapsing"] {
        let closed = try #require(StateFrame(json: state("A", type).json))
        #expect(!closed.isOpen && !closed.focused, "\(type)")
    }
}

/// A focused `TextField` makes the panel key and is reported as `Focus(true)` (spec §15.2); it then
/// keeps every key but Esc.
@MainActor @Test func aFocusedTextFieldTakesTheKeyboardAndItsKeys() {
    let (keyboard, recorder) = keyboard()
    keyboard.textField(focused: true, display: "A")
    #expect(recorder.log == ["A key", HostEvents.focus(true)])
    #expect(!keyboard.pressed(.character("a"), modifiers: [], display: "A"), "typed into the field")
    #expect(keyboard.pressed(.escape, modifiers: [], display: "A"))
    keyboard.textField(focused: false, display: "A")
    #expect(keyboard.pressed(.character("a"), modifiers: [], display: "A"), "the field let go: keys go to the core again")
}
