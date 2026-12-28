import Testing

@testable import NotchoHostKit

private func plugins(_ count: Int) -> [MenuPlugin] {
    (1...count).map { MenuPlugin(id: "dev.p\($0)", name: "P\($0)", enabled: $0.isMultiple(of: 2)) }
}

@Test func theMenuListsOneTogglePerPluginThenTheAppItems() {
    let weather = MenuPlugin(id: "dev.weather", name: "Weather", enabled: true)
    let timer = MenuPlugin(id: "dev.timer", name: "Timer", enabled: false)
    #expect(
        AppMenu.items(plugins: [weather, timer], developerMode: false, mode: .shared) == [
            .plugin(weather), .plugin(timer), .separator, .settings, .installPlugin, .checkForPluginUpdates,
            .developerMode(on: false), .separator, .quit(app: "notcho"),
        ])
}

@Test func withNoPluginsInstalledTheMenuSaysSo() {
    #expect(AppMenu.items(plugins: [], developerMode: true, mode: .shared).prefix(2) == [.noPlugins, .separator])
}

@Test func anUnknownPluginListLeavesThePluginSectionOut() {
    #expect(AppMenu.items(plugins: nil, developerMode: false, mode: .shared).first == .settings)
}

@Test func thirtyTwoPluginsAreAllListedForTheMenuToScroll() {
    let items = AppMenu.items(plugins: plugins(32), developerMode: false, mode: .shared)
    #expect(items.filter { if case .plugin = $0 { true } else { false } }.count == 32)
}

@Test func eachItemHasItsTitleKeyAndState() {
    let on = MenuPlugin(id: "dev.a", name: "A", enabled: true)
    #expect(AppMenuItem.plugin(on).title == "A")
    #expect(AppMenuItem.plugin(on).isOn)
    #expect(!AppMenuItem.plugin(MenuPlugin(id: "dev.b", name: "B", enabled: false)).isOn)
    #expect(AppMenuItem.noPlugins.title == "No Plugins Installed")
    #expect(AppMenuItem.settings.title == "Settings…")
    #expect(AppMenuItem.settings.keyEquivalent == ",")
    #expect(AppMenuItem.installPlugin.title == "Install Plugin…")
    #expect(AppMenuItem.checkForPluginUpdates.title == "Check for Plugin Updates…")
    #expect(AppMenuItem.checkForPluginUpdates.keyEquivalent.isEmpty && AppMenuItem.checkForPluginUpdates.isEnabled)
    #expect(AppMenuItem.developerMode(on: true).title == "Developer Mode")
    #expect(AppMenuItem.developerMode(on: true).isOn)
    #expect(!AppMenuItem.developerMode(on: false).isOn)
    #expect(AppMenuItem.quit(app: "notcho").title == "Quit notcho")
    #expect(AppMenuItem.quit(app: "Weather").title == "Quit Weather")
    #expect(AppMenuItem.quit(app: "notcho").keyEquivalent == "q")
    #expect(AppMenuItem.about(app: "Weather").title == "About Weather")
    #expect(AppMenuItem.about(app: "Weather").keyEquivalent.isEmpty)
    #expect(!AppMenuItem.about(app: "Weather").isOn)
    #expect(AppMenuItem.separator.title.isEmpty)
    #expect(AppMenuItem.installPlugin.keyEquivalent.isEmpty)
    #expect(!AppMenuItem.quit(app: "notcho").isOn)
}

@Test func onlyPluginsAndDeveloperModeAreCoreCommands() {
    #expect(AppMenuItem.plugin(MenuPlugin(id: "dev.a", name: "A", enabled: true)).command == .disable(plugin: "dev.a"))
    #expect(AppMenuItem.plugin(MenuPlugin(id: "dev.a", name: "A", enabled: false)).command == .enable(plugin: "dev.a"))
    #expect(AppMenuItem.developerMode(on: false).command == .setSetting(key: "developerConnection", value: "true"))
    #expect(AppMenuItem.developerMode(on: true).command == .setSetting(key: "developerConnection", value: "false"))
    #expect(AppMenuItem.checkForPluginUpdates.command == .checkForUpdates)
    for item in [AppMenuItem.noPlugins, .separator, .settings, .installPlugin, .about(app: "A"), .quit(app: "A")] {
        #expect(item.command == nil)
    }
}

@Test func onlyNoPluginsInstalledIsDisabled() {
    #expect(!AppMenuItem.noPlugins.isEnabled)
    let plugin = AppMenuItem.plugin(MenuPlugin(id: "dev.a", name: "A", enabled: false))
    for item in [plugin, .separator, .settings, .installPlugin, .developerMode(on: true), .about(app: "A"), .quit(app: "A")] {
        #expect(item.isEnabled)
    }
}

@Test func theCommandHelpersNameTheCoreCommand() {
    #expect(CoreCommand.setEnabled(true, plugin: "dev.a") == .enable(plugin: "dev.a"))
    #expect(CoreCommand.setEnabled(false, plugin: "dev.a") == .disable(plugin: "dev.a"))
    #expect(CoreCommand.developerConnection(true) == .setSetting(key: "developerConnection", value: "true"))
    #expect(CoreCommand.developerConnection(false) == .setSetting(key: "developerConnection", value: "false"))
}

@Test func aStandaloneAppsMenuHasItsSettingsAboutAndQuitUnderItsName() {
    let weather = AppMode.single(name: "Weather", plugin: "w.notchoplugin", development: false)
    let plugin = MenuPlugin(id: "dev.weather", name: "Weather", enabled: true)
    #expect(
        AppMenu.items(plugins: [plugin], developerMode: false, mode: weather) == [
            .settings, .about(app: "Weather"), .separator, .quit(app: "Weather"),
        ])
}

/// Hosting, a standalone app lists the other apps' plugins as toggles (spec §15.8), not its own.
@Test func aHostingStandaloneAppsMenuTogglesTheGuestsPlugins() {
    let weather = AppMode.single(name: "Weather", plugin: "w.notchoplugin", development: false)
    let own = MenuPlugin(id: "dev.weather", name: "Weather", enabled: true)
    let guest = MenuPlugin(id: "dev.timer", name: "Timer", enabled: false, from: "Pomodoro")
    #expect(
        AppMenu.items(plugins: [own, guest], developerMode: false, mode: weather) == [
            .plugin(guest), .separator, .settings, .about(app: "Weather"), .separator, .quit(app: "Weather"),
        ])
    #expect(AppMenuItem.plugin(guest).command == .enable(plugin: "dev.timer"))
}

/// A standalone app's own plugin a block disabled (ADR 0031) is listed while disabled, so it can be enabled again.
@Test func aStandaloneAppListsItsOwnPluginWhileDisabled() {
    let weather = AppMode.single(name: "Weather", plugin: "w.notchoplugin", development: false)
    let own = MenuPlugin(id: "dev.weather", name: "Weather", enabled: false)
    let guest = MenuPlugin(id: "dev.timer", name: "Timer", enabled: true, from: "Pomodoro")
    #expect(
        AppMenu.items(plugins: [own, guest], developerMode: false, mode: weather) == [
            .plugin(own), .plugin(guest), .separator, .settings, .about(app: "Weather"), .separator, .quit(app: "Weather"),
        ])
    #expect(AppMenuItem.plugin(own).command == .enable(plugin: "dev.weather"))
}

@Test func aStandaloneDevelopmentBuildKeepsDeveloperMode() {
    let weather = AppMode.single(name: "Weather", plugin: "w.notchoplugin", development: true)
    #expect(
        AppMenu.items(plugins: nil, developerMode: true, mode: weather) == [
            .settings, .about(app: "Weather"), .developerMode(on: true), .separator, .quit(app: "Weather"),
        ])
}

/// A standalone app that updates itself (Sparkle 2, spec §15.8) offers Check for Updates… after About.
@Test func aStandaloneAppThatUpdatesItselfOffersToCheckForUpdates() {
    let weather = AppMode.single(name: "Weather", plugin: "w.notchoplugin", development: false)
    #expect(
        AppMenu.items(plugins: nil, developerMode: false, mode: weather, updates: true) == [
            .settings, .about(app: "Weather"), .checkForUpdates, .separator, .quit(app: "Weather"),
        ])
    #expect(!AppMenu.items(plugins: nil, developerMode: false, mode: .shared, updates: true).contains(.checkForUpdates))
    let item = AppMenuItem.checkForUpdates
    #expect(item.title == "Check for Updates…")
    #expect(item.command == nil)
    #expect(item.isEnabled)
    #expect(!item.isOn)
    #expect(item.keyEquivalent.isEmpty)
}

/// A standalone app whose plugin the user declined offers it again (spec §15.8), once the list says
/// it isn't installed; the app shell asks the core, so it is no core command.
@Test func aStandaloneAppWithoutItsPluginOffersToEnableIt() {
    let weather = AppMode.single(name: "Weather", plugin: "w.notchoplugin", development: false)
    let app: [AppMenuItem] = [.settings, .about(app: "Weather"), .separator, .quit(app: "Weather")]
    #expect(AppMenu.items(plugins: [], developerMode: false, mode: weather) == [.enablePlugin(app: "Weather"), .separator] + app)
    let guest = MenuPlugin(id: "dev.timer", name: "Timer", enabled: true, from: "Pomodoro")
    #expect(
        AppMenu.items(plugins: [guest], developerMode: false, mode: weather) == [.enablePlugin(app: "Weather"), .plugin(guest), .separator]
            + app)
    let item = AppMenuItem.enablePlugin(app: "Weather")
    #expect(item.title == "Enable Weather…")
    #expect(item.command == nil)
    #expect(item.isEnabled)
    #expect(!item.isOn)
    #expect(item.keyEquivalent.isEmpty)
}
