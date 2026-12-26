import Testing

@testable import NotchoHostKit

private let weatherJSON =
    #"{"id":"dev.weather","name":"Weather","version":"1.2.0","enabled":true,"requested":["network","location"],"granted":["network"],"error":null}"#
private let timerJSON =
    #"{"id":"dev.timer","name":"Timer","version":"0.1.0","enabled":false,"requested":[],"granted":[],"error":"it crashed 3 times"}"#

private func listed() -> [InstalledPlugin] {
    InstalledPlugin.list(json: "[\(weatherJSON),\(timerJSON)]")!
}

@MainActor
private func model() -> (PluginsSettingsModel, () -> [CoreCommand]) {
    var sent: [CoreCommand] = []
    let model = PluginsSettingsModel { sent.append($0) }
    model.plugins = listed()
    return (model, { sent })
}

@Test func theListParsesInTheOrderGiven() {
    let plugins = listed()
    #expect(plugins.map(\.id) == ["dev.weather", "dev.timer"])
    #expect(
        plugins[0]
            == InstalledPlugin(
                id: "dev.weather", name: "Weather", version: "1.2.0", enabled: true, requested: ["network", "location"],
                granted: ["network"], error: nil))
    #expect(plugins[1].error == "it crashed 3 times")
}

/// A guest app's plugin (spec §15.8) says which app it comes from; the menu's toggle keeps it.
@MainActor
@Test func aGuestAppsPluginIsFromItsApp() {
    let guest = #"{"id":"dev.p","name":"P","version":"1.0.0","enabled":true,"requested":[],"granted":[],"error":null,"from":"Pomodoro"}"#
    let plugins = InstalledPlugin.list(json: "[\(weatherJSON),\(guest)]")!
    #expect(plugins[0].from == nil && plugins[0].source == nil)
    #expect(plugins[1].from == "Pomodoro")
    #expect(plugins[1].source == "from Pomodoro")
    let model = PluginsSettingsModel { _ in }
    model.plugins = plugins
    #expect(model.menuPlugins?[1] == MenuPlugin(id: "dev.p", name: "P", enabled: true, from: "Pomodoro"))
}

/// A plugin signed by a revoked key (ADR 0031) is flagged, with the offer to uninstall it.
@Test func aPluginSignedByARevokedKeyIsFlagged() {
    let revoked = #"{"id":"dev.r","name":"R","version":"1.0.0","enabled":false,"requested":[],"granted":[],"error":null,"revoked":true}"#
    let plugins = InstalledPlugin.list(json: "[\(weatherJSON),\(revoked)]")!
    #expect(!plugins[0].revoked && plugins[0].warning == nil, "an older core's list leaves it out")
    #expect(plugins[1].revoked)
    #expect(
        plugins[1].warning
            == "The key that signed it was revoked, so it may not be what its developer made. Uninstall it unless you trust this copy.")
    #expect(InstalledPlugin(id: "a", name: "A", version: "1", enabled: true, requested: [], granted: [], error: nil, revoked: true).revoked)
}

@Test(arguments: [
    "", "{", "{}", #"[{"id":"x"}]"#, "null",
    #"[{"id":"x","name":"X","version":"1","enabled":true,"requested":[],"granted":[],"error":null,"revoked":"yes"}]"#,
])
func aMalformedListDoesNotParse(json: String) {
    #expect(InstalledPlugin.list(json: json) == nil)
}

@Test func anEmptyListParses() {
    #expect(InstalledPlugin.list(json: "[]") == [])
}

@MainActor
@Test func theMenuGetsOneTogglePerPluginOnceTheListIsKnown() {
    let model = PluginsSettingsModel { _ in }
    #expect(model.menuPlugins == nil)
    model.plugins = listed()
    #expect(
        model.menuPlugins == [
            MenuPlugin(id: "dev.weather", name: "Weather", enabled: true), MenuPlugin(id: "dev.timer", name: "Timer", enabled: false),
        ])
}

@MainActor
@Test func enablingAndDisablingAskTheCore() {
    let (model, sent) = model()
    model.setEnabled(false, plugin: "dev.weather")
    model.setEnabled(true, plugin: "dev.timer")
    #expect(sent() == [.disable(plugin: "dev.weather"), .enable(plugin: "dev.timer")])
}

@MainActor
@Test func reorderingSendsTheWholePriorityOrderAndShowsItAtOnce() {
    let (model, sent) = model()
    model.move(from: [1], to: 0)
    #expect(sent() == [.setSetting(key: "priorityOrder", value: #"["dev.timer","dev.weather"]"#)])
    #expect(model.plugins?.map(\.id) == ["dev.timer", "dev.weather"])
    model.move(from: [0], to: 2)
    #expect(model.plugins?.map(\.id) == ["dev.weather", "dev.timer"])
}

@MainActor
@Test func aMoveToTheSamePlaceSendsNothing() {
    let (model, sent) = model()
    model.move(from: [0], to: 1)
    #expect(sent().isEmpty)
}

@MainActor
@Test func aMoveBeforeTheListIsKnownSendsNothing() {
    var sent: [CoreCommand] = []
    let model = PluginsSettingsModel { sent.append($0) }
    model.move(from: [0], to: 1)
    #expect(sent.isEmpty)
}

@MainActor
@Test func ticksAPermissionKeepingTheOthersGrantedInTheRequestedOrder() {
    let (model, sent) = model()
    let weather = model.plugins![0]
    #expect(weather.isGranted("network"))
    #expect(!weather.isGranted("location"))
    model.setPermission("location", granted: true, plugin: weather)
    model.setPermission("network", granted: false, plugin: weather)
    #expect(
        sent() == [
            .grant(plugin: "dev.weather", permissions: ["network", "location"]),
            .grant(plugin: "dev.weather", permissions: []),
        ])
}

@MainActor
@Test func uninstallingWaitsForTheConfirmation() {
    let (model, sent) = model()
    model.askToUninstall(model.plugins![0])
    #expect(model.uninstalling?.id == "dev.weather")
    #expect(sent().isEmpty)
    model.confirmUninstall()
    #expect(sent() == [.uninstall(plugin: "dev.weather")])
    #expect(model.uninstalling == nil)
}

@MainActor
@Test func aCancelledUninstallSendsNothing() {
    let (model, sent) = model()
    model.askToUninstall(model.plugins![1])
    model.cancelUninstall()
    model.confirmUninstall()
    #expect(sent().isEmpty)
    #expect(model.uninstalling == nil)
}

@MainActor
@Test func theConfirmationGoesWhenThePluginIsGoneAndStaysOtherwise() {
    let (model, _) = model()
    model.askToUninstall(model.plugins![0])
    model.plugins = listed()
    #expect(model.uninstalling?.id == "dev.weather")
    model.plugins = [listed()[1]]
    #expect(model.uninstalling == nil)
}
