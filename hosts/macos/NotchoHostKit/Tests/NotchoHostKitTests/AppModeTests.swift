import Foundation
import Testing

@testable import NotchoHostKit

private func read(_ json: String?, name: String = "Weather") throws(AppModeError) -> AppMode {
    try AppMode.read(config: json.map { Data($0.utf8) }, name: name)
}

@Test func aBundleWithoutAConfigIsNotchoApp() throws {
    #expect(try read(nil) == .shared)
}

@Test func theConfigNamesTheOnePluginTheAppRuns() throws {
    #expect(try read(#"{"plugin":"weather.notchoplugin"}"#) == .single(name: "Weather", plugin: "weather.notchoplugin", development: false))
    #expect(
        try read(#"{"plugin":"weather.notchoplugin","development":true,"later":1}"#)
            == .single(name: "Weather", plugin: "weather.notchoplugin", development: true))
}

@Test(arguments: [
    "", "[]", "{}", #"{"plugin":1}"#, #"{"plugin":"weather.zip"}"#, #"{"plugin":"../weather.notchoplugin"}"#,
    #"{"plugin":"a/weather.notchoplugin"}"#, #"{"plugin":".notchoplugin"}"#, #"{"plugin":"a\\b.notchoplugin"}"#,
    #"{"plugin":"a:b.notchoplugin"}"#, #"{"plugin":"weather.notchoplugin","development":"yes"}"#,
])
func aConfigThatIsntValidIsRefused(_ json: String) {
    #expect(throws: AppModeError.invalidConfig) { try read(json) }
}

@Test func anEmptyNameIsRefused() {
    #expect(throws: AppModeError.invalidConfig) { try read(#"{"plugin":"w.notchoplugin"}"#, name: "") }
}

@Test func theErrorSaysWhichFileIsWrong() {
    #expect(AppModeError.invalidConfig.message == "The app's notcho-app.json isn't valid.")
}

@Test func notchoAppManagesPluginsAndBundlesFocus() {
    let mode = AppMode.shared
    #expect(mode.name == "notcho")
    #expect(mode.managesPlugins)
    #expect(mode.onboards)
    #expect(mode.bundledPlugin == "focus.notchoplugin")
    #expect(mode.hasDeveloperConnection)
    #expect(mode.settingsPanes == [.general, .plugins, .developer])
    #expect(mode.pluginsPaneTitle == "Plugins")
}

@Test func aStandaloneAppRunsItsOwnPluginAlone() {
    let mode = AppMode.single(name: "Weather", plugin: "weather.notchoplugin", development: false)
    #expect(mode.name == "Weather")
    #expect(!mode.managesPlugins)
    #expect(!mode.onboards)
    #expect(mode.bundledPlugin == "weather.notchoplugin")
    #expect(!mode.hasDeveloperConnection)
    #expect(mode.settingsPanes == [.general, .plugins])
    #expect(mode.pluginsPaneTitle == "Plugin")
}

@Test func aDevelopmentBuildKeepsTheDeveloperConnection() {
    let mode = AppMode.single(name: "Weather", plugin: "weather.notchoplugin", development: true)
    #expect(mode.hasDeveloperConnection)
    #expect(mode.settingsPanes == [.general, .plugins, .developer])
}
