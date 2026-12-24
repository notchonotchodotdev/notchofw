import Carbon.HIToolbox
import Foundation
import Testing

@testable import NotchoHostKit

/// The Carbon adapter as a log of what was asked of it.
@MainActor
private final class Registrar: HotkeyRegistering {
    var shortcuts: [SystemShortcut] = []
    var status: Int32 = 0
    var log: [String] = []
    var sent: [String] = []

    func systemShortcuts() -> [SystemShortcut] { shortcuts }
    func register(_ hotkey: Hotkey) -> Int32 {
        log.append("register \(hotkey)")
        return status
    }
    func unregister() { log.append("unregister") }
}

private func hotkey(_ key: String, _ modifiers: [String]) -> Hotkey? {
    let names = modifiers.map { "\"\($0)\"" }.joined(separator: ",")
    return Hotkey(setting: #"{"key":"\#(key)","modifiers":[\#(names)]}"#)
}

@MainActor
private func hotkeys(display: String? = "A") -> (Hotkeys, Registrar) {
    let registrar = Registrar()
    let hotkeys = Hotkeys(registrar: registrar, display: { display }, send: { registrar.sent.append($0) })
    return (hotkeys, registrar)
}

@Test func theSettingReadsAsCarbonsKeyCodeAndModifiers() throws {
    let n = try #require(hotkey("n", ["option", "control", "control"]))
    #expect(n.keyCode == UInt32(kVK_ANSI_N))
    #expect(n.modifiers.rawValue == UInt32(controlKey | optionKey))
    #expect("\(n)" == "⌃⌥N")
    #expect(Hotkey.standard == n, "the default is ⌃⌥N")
    let all = try #require(hotkey("7", ["command", "shift", "option", "control"]))
    #expect(all.keyCode == UInt32(kVK_ANSI_7))
    #expect(all.modifiers.rawValue == UInt32(cmdKey | shiftKey | optionKey | controlKey))
    #expect("\(all)" == "⌃⌥⇧⌘7")
    #expect(hotkey("F13", [])?.keyCode == UInt32(kVK_F13))
}

@Test func everyKeyTheSettingAllowsHasItsKeyCode() {
    let letters: [(String, Int)] = [
        ("A", kVK_ANSI_A), ("B", kVK_ANSI_B), ("C", kVK_ANSI_C), ("D", kVK_ANSI_D), ("E", kVK_ANSI_E), ("F", kVK_ANSI_F),
        ("G", kVK_ANSI_G), ("H", kVK_ANSI_H), ("I", kVK_ANSI_I), ("J", kVK_ANSI_J), ("K", kVK_ANSI_K), ("L", kVK_ANSI_L),
        ("M", kVK_ANSI_M), ("N", kVK_ANSI_N), ("O", kVK_ANSI_O), ("P", kVK_ANSI_P), ("Q", kVK_ANSI_Q), ("R", kVK_ANSI_R),
        ("S", kVK_ANSI_S), ("T", kVK_ANSI_T), ("U", kVK_ANSI_U), ("V", kVK_ANSI_V), ("W", kVK_ANSI_W), ("X", kVK_ANSI_X),
        ("Y", kVK_ANSI_Y), ("Z", kVK_ANSI_Z), ("0", kVK_ANSI_0), ("1", kVK_ANSI_1), ("2", kVK_ANSI_2), ("3", kVK_ANSI_3),
        ("4", kVK_ANSI_4), ("5", kVK_ANSI_5), ("6", kVK_ANSI_6), ("7", kVK_ANSI_7), ("8", kVK_ANSI_8), ("9", kVK_ANSI_9),
    ]
    let functions = [
        kVK_F1, kVK_F2, kVK_F3, kVK_F4, kVK_F5, kVK_F6, kVK_F7, kVK_F8, kVK_F9, kVK_F10, kVK_F11, kVK_F12, kVK_F13, kVK_F14,
        kVK_F15, kVK_F16, kVK_F17, kVK_F18, kVK_F19, kVK_F20,
    ]
    for (key, code) in letters { #expect(hotkey(key, ["command"])?.keyCode == UInt32(code), "\(key)") }
    for (n, code) in functions.enumerated() { #expect(hotkey("F\(n + 1)", [])?.keyCode == UInt32(code), "F\(n + 1)") }
}

@Test func aSettingThatIsntAHotkeyReadsAsNone() {
    #expect(hotkey("F21", ["command"]) == nil)
    #expect(hotkey("F0", ["command"]) == nil)
    #expect(hotkey("NN", ["command"]) == nil)
    #expect(hotkey("é", ["command"]) == nil)
    #expect(hotkey("", ["command"]) == nil)
    #expect(hotkey("N", ["hyper"]) == nil)
    #expect(Hotkey(setting: "nonsense") == nil)
    #expect(Hotkey(setting: #"{"key":"N"}"#) == nil)
}

@Test func onlyCombinationsWithControlOrCommandOrAFunctionKeyAreAllowed() {
    #expect(hotkey("N", ["control"])?.isAllowed == true)
    #expect(hotkey("N", ["command"])?.isAllowed == true)
    #expect(hotkey("N", ["option", "shift", "command"])?.isAllowed == true)
    #expect(hotkey("F5", [])?.isAllowed == true)
    #expect(hotkey("F5", ["shift"])?.isAllowed == true)
    #expect(hotkey("N", [])?.isAllowed == false, "no modifier")
    #expect(hotkey("N", ["shift"])?.isAllowed == false, "Shift alone")
    #expect(hotkey("N", ["option"])?.isAllowed == false, "Option alone: unproven in the sandbox (ADR 0007)")
    #expect(hotkey("N", ["option", "shift"])?.isAllowed == false, "Option and Shift: accented characters")
}

@MainActor @Test func aFreeHotkeyIsRegistered() throws {
    let (hotkeys, registrar) = hotkeys()
    #expect(hotkeys.set(.standard) == .registered)
    #expect(registrar.log == ["unregister", "register ⌃⌥N"])
    #expect(hotkeys.current == .standard)
}

@MainActor @Test func aCombinationTheRulesRefuseIsAConflictAndNotRegistered() throws {
    let (hotkeys, registrar) = hotkeys()
    let optionN = try #require(hotkey("N", ["option"]))
    #expect(hotkeys.set(optionN) == .conflict(.notAllowed))
    #expect(registrar.log == ["unregister"])
    #expect(hotkeys.current == nil)
}

@MainActor @Test func aHotkeyTheSystemUsesIsAConflictAndNotRegistered() throws {
    let (hotkeys, registrar) = hotkeys()
    let spotlight = try #require(hotkey("N", ["command"]))
    // Spotlight-like entry with a high, non-modifier bit set (masked away), and a disabled twin.
    registrar.shortcuts = [
        SystemShortcut(keyCode: spotlight.keyCode, modifiers: UInt32(cmdKey) | 1 << 17, enabled: true),
        SystemShortcut(keyCode: Hotkey.standard.keyCode, modifiers: UInt32(controlKey | optionKey), enabled: false),
    ]
    #expect(hotkeys.set(spotlight) == .conflict(.system))
    #expect(registrar.log == ["unregister"])
    #expect(hotkeys.set(.standard) == .registered, "a disabled system shortcut takes nothing")
}

@MainActor @Test func aSystemShortcutWithOtherModifiersOrKeyIsNoConflict() throws {
    let (hotkeys, registrar) = hotkeys()
    registrar.shortcuts = [
        SystemShortcut(keyCode: Hotkey.standard.keyCode, modifiers: UInt32(controlKey), enabled: true),
        SystemShortcut(keyCode: Hotkey.standard.keyCode + 1, modifiers: UInt32(controlKey | optionKey), enabled: true),
    ]
    #expect(hotkeys.set(.standard) == .registered)
}

@MainActor @Test func aHotkeyCarbonRefusesIsAConflict() {
    let (hotkeys, registrar) = hotkeys()
    registrar.status = Int32(eventHotKeyExistsErr)
    #expect(hotkeys.set(.standard) == .conflict(.registration(status: -9878)))
    #expect(hotkeys.current == nil)
}

@MainActor @Test func changingTheHotkeyUnregistersTheOldOneFirst() throws {
    let (hotkeys, registrar) = hotkeys()
    let commandF5 = try #require(hotkey("F5", ["command"]))
    _ = hotkeys.set(.standard)
    #expect(hotkeys.set(commandF5) == .registered)
    #expect(registrar.log == ["unregister", "register ⌃⌥N", "unregister", "register ⌘F5"])
    #expect(hotkeys.current == commandF5)
}

@MainActor @Test func clearingTheHotkeyUnregistersIt() {
    let (hotkeys, registrar) = hotkeys()
    _ = hotkeys.set(.standard)
    #expect(hotkeys.set(nil) == .cleared)
    #expect(registrar.log.last == "unregister")
    #expect(hotkeys.current == nil)
}

@MainActor @Test func pressingTheHotkeyTellsTheCoreTheDisplayTheUserIsOn() {
    let (hotkeys, registrar) = hotkeys()
    hotkeys.pressed()
    #expect(registrar.sent == [#"{"type":"hotkey","value":{"display":"A"}}"#])
}

@MainActor @Test func aPressWithNoScreenSendsNothing() {
    let (hotkeys, registrar) = hotkeys(display: nil)
    hotkeys.pressed()
    #expect(registrar.sent.isEmpty)
}

@Test func eachConflictTellsTheUserWhatToDo() throws {
    let optionN = try #require(hotkey("N", ["option"]))
    #expect(HotkeyConflict.notAllowed.message(optionN) == "The hotkey ⌥N needs ⌃ or ⌘, or a function key. Choose another in Settings.")
    #expect(
        HotkeyConflict.system.message(.standard) == "The hotkey ⌃⌥N is a system shortcut. Choose another in Settings.")
    #expect(
        HotkeyConflict.registration(status: -9878).message(.standard)
            == "The hotkey ⌃⌥N couldn't be registered (error -9878). Choose another in Settings.")
}

@MainActor
@Test func aHotkeysConflictIsCheckedWithoutRegisteringIt() throws {
    let registrar = ConflictProbe()
    let hotkeys = Hotkeys(registrar: registrar, display: { nil }, send: { _ in })
    #expect(hotkeys.conflict(try #require(Hotkey(setting: #"{"key":"N","modifiers":["shift"]}"#))) == .notAllowed)
    #expect(hotkeys.conflict(try #require(Hotkey(setting: #"{"key":"N","modifiers":["command"]}"#))) == .system)
    #expect(hotkeys.conflict(.standard) == nil)
    #expect(registrar.registered == 0)
}

@MainActor
private final class ConflictProbe: HotkeyRegistering {
    var registered = 0
    func systemShortcuts() -> [SystemShortcut] { [SystemShortcut(keyCode: 0x2D, modifiers: KeyModifiers.command.rawValue, enabled: true)] }
    func register(_ hotkey: Hotkey) -> Int32 {
        registered += 1
        return 0
    }
    func unregister() {}
}
