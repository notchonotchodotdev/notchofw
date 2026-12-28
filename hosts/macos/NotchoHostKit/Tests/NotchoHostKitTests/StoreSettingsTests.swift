import Testing

@testable import NotchoHostKit

private let focusJSON = """
    {"id":"dev.focus","name":"Focus","summary":"A pomodoro timer","category":"widgets","domain":"example.com",
     "rating":4.5,"version":"1.2.0","permissions":["notch.alert","storage"],"installed":"1.0.0","action":"update"}
    """
private let bareJSON = """
    {"id":"dev.bare","name":"dev.bare","summary":null,"category":null,"domain":null,"rating":null,
     "version":"0.1.0","permissions":[],"installed":null,"action":"install"}
    """
private let readyJSON = """
    {"state":"ready","error":null,"marketplace":"notcho marketplace","query":"fo","category":"widgets",
     "categories":["games","widgets"],"listings":[\(focusJSON),\(bareJSON)]}
    """

@MainActor
private func model() -> (StoreSettingsModel, () -> [CoreCommand]) {
    var sent: [CoreCommand] = []
    let model = StoreSettingsModel { sent.append($0) }
    model.store = StoreReport.parse(json: readyJSON)
    return (model, { sent })
}

@Test func theStoreParses() throws {
    let store = try #require(StoreReport.parse(json: readyJSON))
    #expect(store.state == .ready)
    #expect(store.categories == ["games", "widgets"])
    #expect(store.badge == "Verified by notcho marketplace")
    let focus = store.listings[0]
    #expect(focus.id == "dev.focus" && focus.domain == "example.com" && focus.installed == "1.0.0")
    #expect(focus.action == .update)
    #expect(focus.ratingText == "Rated 4.5 of 5")
    #expect(focus.asks == "Asks for: \(PermissionSheet.label("notch.alert")), \(PermissionSheet.label("storage"))")
    let bare = store.listings[1]
    #expect(bare.ratingText == nil && bare.asks == nil && bare.summary == nil && bare.action == .install)
}

@Test func aStoreThatDoesntParseIsNil() {
    #expect(StoreReport.parse(json: "{") == nil)
    #expect(StoreReport.parse(json: readyJSON.replacingOccurrences(of: #""ready""#, with: #""later""#)) == nil)
}

@Test func aFailedStoreSaysWhyAndWithoutAMarketplaceHasNoBadge() throws {
    let failed = #"{"state":"failed","error":"it timed out","marketplace":null,"query":"","category":null,"categories":[],"listings":[]}"#
    let store = try #require(StoreReport.parse(json: failed))
    #expect(store.failure == "The store couldn't load: it timed out")
    #expect(store.badge == nil)
    let unknown = failed.replacingOccurrences(of: #""it timed out""#, with: "null")
    #expect(StoreReport.parse(json: unknown)?.failure == "The store couldn't load: ")
}

@MainActor
@Test func openingSearchingChoosingAndInstallingAskTheCore() {
    let (model, sent) = model()
    model.open()
    model.search("fo")
    model.search("foc")
    model.choose(category: "games")
    model.choose(category: nil)
    model.install(model.store!.listings[1])
    #expect(
        sent() == [
            .openStore, .searchStore(text: "foc", category: "widgets"), .searchStore(text: "fo", category: "games"),
            .searchStore(text: "fo", category: nil), .installFromStore(plugin: "dev.bare"),
        ])
}

@MainActor
@Test func beforeTheCoreReportsTheSearchStartsEmpty() {
    var sent: [CoreCommand] = []
    let model = StoreSettingsModel { sent.append($0) }
    model.search("")
    model.search("a")
    model.choose(category: "games")
    #expect(sent == [.searchStore(text: "a", category: nil), .searchStore(text: "", category: "games")])
}
