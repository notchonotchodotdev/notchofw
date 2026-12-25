import Foundation
import Testing

@testable import NotchoHostKit

private struct Refused: Error, LocalizedError {
    var errorDescription: String? { "refused" }
}

@MainActor
private final class FakeLoginItem: LoginItem {
    var status: LoginItemStatus = .notRegistered
    var fails = false
    var calls: [String] = []

    func register() throws {
        calls.append("register")
        if fails { throw Refused() }
        status = .enabled
    }

    func unregister() throws {
        calls.append("unregister")
        if fails { throw Refused() }
        status = .notRegistered
    }
}

@MainActor
private func model(
    conflict: HotkeyConflict? = nil, later: @escaping @MainActor (@escaping @MainActor () -> Void) -> Void = { $0() }
) -> (GeneralSettingsModel, FakeLoginItem, () -> [CoreCommand]) {
    var sent: [CoreCommand] = []
    let login = FakeLoginItem()
    let model = GeneralSettingsModel(login: login, conflict: { _ in conflict }, run: { sent.append($0) }, later: later)
    return (model, login, { sent })
}

@Test func theGeneralSettingsAreReadWithTheirDefaults() throws {
    let defaults = HostSettings.defaults
    #expect(defaults.display == .builtIn)
    #expect(defaults.compactWidth == 120)
    #expect(defaults.hidesInFullScreen)
    let read = try #require(
        HostSettings(json: #"{"display":{"id":"D-1"},"compactWidth":48.5,"hideInFullScreen":false}"#))
    #expect(read.display == .id("D-1"))
    #expect(read.compactWidth == 48.5)
    #expect(!read.hidesInFullScreen)
}

@Test(arguments: [("builtIn", DisplayChoice.builtIn), ("main", .main), ("all", .all)])
func namedDisplayChoicesAreRead(name: String, choice: DisplayChoice) throws {
    #expect(try #require(HostSettings(json: #"{"display":"\#(name)"}"#)).display == choice)
}

@Test(arguments: [#""left""#, "7", #"{"name":"x"}"#])
func anUnknownDisplayChoiceIsRefused(display: String) {
    #expect(HostSettings(json: #"{"display":\#(display)}"#) == nil)
}

@Test(arguments: [
    (DisplayChoice.builtIn, #""builtIn""#), (.main, #""main""#), (.all, #""all""#), (.id("D \"1\""), #"{"id":"D \"1\""}"#),
])
func displayChoicesAreWrittenAsTheSettingsFileStoresThem(choice: DisplayChoice, json: String) {
    #expect(choice.json == json)
}

@Test func theDisplayOptionsAreTheNamedOnesThenEachConnectedDisplay() {
    #expect(DisplayChoice.options(connected: ["A", "B"], current: .main) == [.builtIn, .main, .all, .id("A"), .id("B")])
}

@Test func aChosenDisplayThatIsNotConnectedStaysAnOption() {
    #expect(DisplayChoice.options(connected: ["A"], current: .id("gone")) == [.builtIn, .main, .all, .id("A"), .id("gone")])
}

@Test func aRecordedKeyBecomesAHotkey() throws {
    let hotkey = try #require(Hotkey(keyCode: 0x2D, modifiers: [.command, .shift]))
    #expect(hotkey.description == "⇧⌘N")
    #expect(hotkey.settingJSON == #"{"key":"N","modifiers":["shift","command"]}"#)
    #expect(Hotkey.standard.settingJSON == #"{"key":"N","modifiers":["control","option"]}"#)
    #expect(Hotkey(keyCode: 0x60, modifiers: [])?.description == "F5")
    #expect(Hotkey(keyCode: 0x31, modifiers: [.command]) == nil, "space isn't a hotkey key")
}

@MainActor
@Test func eachGeneralSettingIsSentToTheCoreLive() {
    let (model, _, sent) = model()
    model.setDisplay(.all)
    model.setCompactWidth(64)
    model.setHidesInFullScreen(false)
    model.setHidesFromSharing(true)
    #expect(
        sent() == [
            .setSetting(key: "display", value: #""all""#), .setSetting(key: "compactWidth", value: "64.0"),
            .setSetting(key: "hideInFullScreen", value: "false"), .setSetting(key: "hideFromSharing", value: "true"),
        ])
}

@MainActor
@Test(arguments: [23.9, 120.1, .nan])
func aCompactWidthOutOfRangeIsNotSent(width: Double) {
    let (model, _, sent) = model()
    model.setCompactWidth(width)
    #expect(sent().isEmpty)
    #expect(GeneralSettingsModel.compactWidths == 24...120)
}

@MainActor
@Test func aRecordedHotkeyIsSentAndClearsTheLastProblem() {
    let (model, _, sent) = model()
    model.record(keyCode: 0x31, modifiers: [.command])
    #expect(model.hotkeyProblem == "That key can't be a hotkey: use a letter, a digit or F1–F20.")
    model.record(keyCode: 0x2D, modifiers: [.command])
    #expect(sent() == [.setSetting(key: "hotkey", value: #"{"key":"N","modifiers":["command"]}"#)])
    #expect(model.hotkeyProblem == nil)
}

@MainActor
@Test func aConflictingHotkeyIsReportedAndNotSent() {
    let (model, _, sent) = model(conflict: .system)
    model.record(keyCode: 0x2D, modifiers: [.command])
    #expect(sent().isEmpty)
    #expect(model.hotkeyProblem == "The hotkey ⌘N is a system shortcut. Choose another in Settings.")
}

@MainActor
@Test func theReportedSettingsAreShown() throws {
    let (model, _, _) = model()
    #expect(model.settings == .defaults)
    let reported = try #require(HostSettings(json: #"{"compactWidth":30}"#))
    model.settings = reported
    #expect(model.settings.compactWidth == 30)
}

@MainActor
@Test func launchAtLoginRegistersAndUnregistersTheApp() {
    let (model, login, _) = model()
    #expect(!model.launchesAtLogin)
    model.setLaunchAtLogin(true)
    #expect(model.launchesAtLogin)
    #expect(model.loginNote == nil)
    model.setLaunchAtLogin(false)
    #expect(!model.launchesAtLogin)
    #expect(login.calls == ["register", "unregister"])
}

@MainActor
@Test func launchAtLoginTheUserTurnedOffInSystemSettingsShowsTheActualStatus() {
    let (model, login, _) = model()
    model.setLaunchAtLogin(true)
    login.status = .requiresApproval
    model.refreshLogin()
    #expect(!model.launchesAtLogin)
    #expect(model.loginNote == "Allow notcho in System Settings → General → Login Items to launch it at login.")
    login.status = .notFound
    model.refreshLogin()
    #expect(model.loginNote == "Launch at login needs notcho in the Applications folder.")
}

@MainActor
@Test func aLoginItemChangeThatFailsIsReportedUntilTheNextChange() {
    let (model, login, _) = model()
    login.fails = true
    model.setLaunchAtLogin(true)
    #expect(!model.launchesAtLogin)
    #expect(model.loginNote == "Launch at login couldn't be changed: refused")
    login.fails = false
    model.setLaunchAtLogin(true)
    #expect(model.loginNote == nil)
    login.fails = true
    model.setLaunchAtLogin(false)
    #expect(model.launchesAtLogin)
    #expect(model.loginNote == "Launch at login couldn't be changed: refused")
}

/// The user's own look (spec §9.1): left out, the built-in one.
@Test func theUsersAppearanceIsReadWithItsDefaults() throws {
    #expect(HostSettings.defaults.appearance.position == .center)
    #expect(HostSettings.defaults.appearance.background == .rgba(red: 0, green: 0, blue: 0, alpha: 1))
    let read = try #require(HostSettings(json: #"{"appearance":{"position":"left","background":"red"}}"#))
    #expect(read.appearance.position == .left)
    #expect(read.appearance.background == .named("red"))
    #expect(try #require(HostSettings(json: #"{"appearance":{"position":"up"}}"#)).appearance.position == .center)
    #expect(try #require(HostSettings(json: #"{"appearance":3}"#)).appearance == HostSettings.defaults.appearance)
}

/// Changing one field of the look keeps the others the user set, in Settings or the file.
@MainActor
@Test func aChangeToTheLookKeepsItsOtherFields() throws {
    let (model, _, sent) = model()
    model.settings = try #require(
        HostSettings(json: ##"{"appearance":{"background":"#FF0000","shadow":{"radius":10,"opacity":0.5}}}"##))
    model.setPosition(.right)
    model.setBackground(red: 1, green: 0.5, blue: 0, alpha: 1)
    #expect(
        sent() == [
            .setSetting(key: "appearance", value: ##"{"background":"#FF0000","position":"right","shadow":{"opacity":0.5,"radius":10}}"##),
            .setSetting(key: "appearance", value: ##"{"background":"#FF8000FF","shadow":{"opacity":0.5,"radius":10}}"##),
        ], "each from the look the core reported")
}

/// The colour picker's components can fall outside sRGB (extended range): they are clamped.
@MainActor
@Test func aBackgroundIsSentAsHex() {
    let (model, _, sent) = model()
    model.setBackground(red: -0.2, green: 1.4, blue: 0.2, alpha: 0)
    #expect(sent() == [.setSetting(key: "appearance", value: ##"{"background":"#00FF3300"}"##)])
}

/// A drag of the colour picker changes it many times: only the colour it rests on is sent, once
/// the picker has been still for a moment, and it shows at once meanwhile.
@MainActor
@Test func aBackgroundIsSentOnceThePickerRests() {
    var pending: [@MainActor () -> Void] = []
    let (model, _, sent) = model(later: { pending.append($0) })
    model.setBackground(red: 1, green: 0, blue: 0, alpha: 1)
    model.setBackground(red: 0, green: 1, blue: 0, alpha: 1)
    #expect(sent().isEmpty)
    #expect(model.background == NotchColor("#00FF00FF"), "the picker shows the colour being dragged")
    pending.removeFirst()()
    #expect(sent().isEmpty, "a later change restarts the wait")
    pending.removeFirst()()
    #expect(sent() == [.setSetting(key: "appearance", value: ##"{"background":"#00FF00FF"}"##)])
    model.setBackground(red: 0, green: 0, blue: 1, alpha: 1)
    pending.removeFirst()()
    #expect(sent().count == 2, "a new drag is sent too")
}

/// The core's report is what shows once it comes: the colour sent, or the file's if it changed.
@MainActor
@Test func theReportedLookReplacesTheColourShown() throws {
    var pending: [@MainActor () -> Void] = []
    let (model, _, _) = model(later: { pending.append($0) })
    #expect(model.background == HostSettings.defaults.appearance.background)
    model.setBackground(red: 1, green: 0, blue: 0, alpha: 1)
    model.settings = try #require(HostSettings(json: ##"{"appearance":{"background":"#0000FF"}}"##))
    #expect(model.background == NotchColor("#0000FF"))
}
