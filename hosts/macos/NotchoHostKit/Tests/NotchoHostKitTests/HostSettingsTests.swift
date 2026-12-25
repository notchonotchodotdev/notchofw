import Testing

@testable import NotchoHostKit

/// The settings JSON the core reports, with `hotkey` and `hideFromSharing` as given.
private func reported(hotkey: String = #"{"key":"k","modifiers":["command"]}"#, sharing: String = "true") -> String {
    #"{"display":"builtIn","hotkey":\#(hotkey),"compactWidth":120.0,"hideFromSharing":\#(sharing),"priorityOrder":[]}"#
}

@Test func theHotkeyAndSharingSettingsAreRead() throws {
    let settings = try #require(HostSettings(json: reported()))
    #expect(settings.hotkey == Hotkey(setting: #"{"key":"K","modifiers":["command"]}"#))
    #expect(settings.hidesFromSharing)
    #expect(!settings.developerConnection)
}

@Test func theDeveloperConnectionIsRead() throws {
    #expect(try #require(HostSettings(json: #"{"developerConnection":true}"#)).developerConnection)
}

@Test func whetherTheUserWasOnboardedIsReadAndOffWhenMissing() throws {
    #expect(try #require(HostSettings(json: #"{"onboarded":true}"#)).onboarded)
    #expect(try !#require(HostSettings(json: "{}")).onboarded)
}

@MainActor
@Test func everyReportedSettingsObjectReachesTheListener() throws {
    let applier = HostSettingsApplier(hotkey: { _ in }, hidesFromSharing: { _ in })
    var heard: [HostSettings] = []
    let settings = try #require(HostSettings(json: "{}"))
    applier.apply(settings)
    applier.reported = { heard.append($0) }
    applier.apply(settings)
    applier.apply(settings)
    #expect(heard == [settings, settings])
}

@Test func aClearedOrMissingHotkeyAndAMissingSharingSettingReadAsNone() throws {
    let cleared = try #require(HostSettings(json: reported(hotkey: "null", sharing: "false")))
    #expect(cleared.hotkey == nil)
    #expect(!cleared.hidesFromSharing)
    let missing = try #require(HostSettings(json: "{}"))
    #expect(missing == cleared)
}

@Test(arguments: [
    "", "[]", "{", reported(hotkey: #"{"key":"K"}"#), reported(sharing: "1"), #"{"developerConnection":1}"#, #"{"onboarded":"yes"}"#,
])
func settingsThatDoNotParseAreRefused(json: String) {
    #expect(HostSettings(json: json) == nil)
}

@Test func aHotkeyThisHostCannotRegisterReadsAsNone() throws {
    let settings = try #require(HostSettings(json: reported(hotkey: #"{"key":"F30","modifiers":[]}"#)))
    #expect(settings.hotkey == nil)
}

@MainActor
@Test func eachSettingIsAppliedFirstAndThenOnlyWhenItChanges() throws {
    var applied: [String] = []
    let applier = HostSettingsApplier(
        hotkey: { applied.append("hotkey \($0.map(String.init(describing:)) ?? "none")") },
        hidesFromSharing: { applied.append("sharing \($0)") })
    let k = try #require(HostSettings(json: reported(sharing: "false")))
    let cleared = try #require(HostSettings(json: reported(hotkey: "null", sharing: "false")))
    let sharing = try #require(HostSettings(json: reported(hotkey: "null", sharing: "true")))
    applier.apply(cleared)
    #expect(applied == ["hotkey none", "sharing false"], "both at first, even off")
    applier.apply(cleared)
    applier.apply(k)
    applier.apply(k)
    applier.apply(sharing)
    #expect(applied == ["hotkey none", "sharing false", "hotkey ⌘K", "hotkey none", "sharing true"])
}
