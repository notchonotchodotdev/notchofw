import Foundation
import Testing

@testable import NotchoHostKit

private func read(_ json: String?) throws(AppModeError) -> AppMode {
    try AppMode.read(config: json.map { Data($0.utf8) })
}

/// The config `notcho build --app` writes (spec §15.8), with `plugin` and `extra` fields.
private func config(_ plugin: String = #""Plugins/weather-1.0.0.notchoplugin""#, extra: String = "") -> String {
    #"{"plugin":\#(plugin),"app":{"name":"Weather","bundleId":"com.example.weather","icon":null,"version":"1.0.0","copyright":null,"category":"utilities","minimumSystemVersion":"14.0"}\#(extra)}"#
}

@Test func aBundleWithoutAConfigIsNotchoApp() throws {
    #expect(try read(nil) == .shared)
}

@Test func theConfigNamesTheOnePluginTheAppRuns() throws {
    let plugin = "Plugins/weather-1.0.0.notchoplugin"
    #expect(try read(config()) == .single(name: "Weather", plugin: plugin, development: false))
    #expect(try read(config(extra: #","development":true,"later":1"#)) == .single(name: "Weather", plugin: plugin, development: true))
}

@Test(arguments: [
    "", "[]", "{}", #"{"plugin":"Plugins/w.notchoplugin"}"#, #"{"plugin":"Plugins/w.notchoplugin","app":{}}"#,
    #"{"plugin":"Plugins/w.notchoplugin","app":{"name":""}}"#, config("1"), config(#""Plugins/weather.zip""#),
    config(#""weather.notchoplugin""#), config(#""Plugins/../weather.notchoplugin""#), config(#""Plugins/a/w.notchoplugin""#),
    config(#""Plugins/.notchoplugin""#), config(#""Plugins/a\\b.notchoplugin""#), config(#""Plugins/a:b.notchoplugin""#),
    config(extra: #","development":"yes""#),
])
func aConfigThatIsntValidIsRefused(_ json: String) {
    #expect(throws: AppModeError.invalidConfig) { try read(json) }
}

@Test func theErrorSaysWhichFileIsWrong() {
    #expect(AppModeError.invalidConfig.message == "The app's notcho-app.json isn't valid.")
}

@Test func notchoAppManagesPluginsAndBundlesFocus() {
    let mode = AppMode.shared
    #expect(mode.name == "notcho")
    #expect(mode.managesPlugins)
    #expect(mode.onboards)
    #expect(mode.bundledPlugin == "Plugins/focus.notchoplugin")
    #expect(mode.hasDeveloperConnection)
    #expect(mode.settingsPanes == [.general, .plugins, .store, .developer])
    #expect(mode.pluginsPaneTitle == "Plugins")
    #expect(!mode.isDevelopmentBuild)
}

@Test func aStandaloneAppRunsItsOwnPluginAlone() {
    let mode = AppMode.single(name: "Weather", plugin: "Plugins/weather.notchoplugin", development: false)
    #expect(mode.name == "Weather")
    #expect(!mode.managesPlugins)
    #expect(!mode.onboards)
    #expect(mode.bundledPlugin == "Plugins/weather.notchoplugin")
    #expect(!mode.hasDeveloperConnection)
    #expect(mode.settingsPanes == [.general, .plugins])
    #expect(mode.pluginsPaneTitle == "Plugin")
    #expect(!mode.isDevelopmentBuild)
}

@Test func aDevelopmentBuildKeepsTheDeveloperConnection() {
    let mode = AppMode.single(name: "Weather", plugin: "weather.notchoplugin", development: true)
    #expect(mode.hasDeveloperConnection)
    #expect(mode.settingsPanes == [.general, .plugins, .developer])
    // It hosts its own plugin, whichever app hosts the others (spec §15.8).
    #expect(mode.isDevelopmentBuild)
}

/// A standalone app's Info.plist has its own version (spec §15.8); the core checks plugins and ranks
/// the handoff by the notcho runtime the app embeds.
@Test func theRuntimeVersionIsNotchosNotTheApps() {
    let info: [String: Any] = ["CFBundleShortVersionString": "7.3.0", "NotchoRuntimeVersion": "1.2.0"]
    #expect(AppMode.runtimeVersion(info: info) == "1.2.0")
}

@Test func anInfoPlistWithoutTheRuntimeVersionGivesZero() {
    for info: [String: Any]? in [nil, [:], ["NotchoRuntimeVersion": 1], ["CFBundleShortVersionString": "7.3.0"]] {
        #expect(AppMode.runtimeVersion(info: info) == "0.0.0")
    }
}

/// A standalone app offers its one plugin at each launch while it isn't installed (spec §15.8);
/// notcho.app never offers again a bundled plugin the user declined or uninstalled (§15.6).
@Test func onlyAStandaloneAppOffersItsPluginAgain() {
    #expect(!AppMode.shared.offersPluginAgain)
    #expect(AppMode.single(name: "Weather", plugin: "Plugins/w.notchoplugin", development: false).offersPluginAgain)
}
