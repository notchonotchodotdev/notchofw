import Foundation
import Observation

/// One listing of the in-app store as the core reports it (spec §13.6, `PluginsObserver.storeChanged`).
public struct StoreListing: Sendable, Equatable, Identifiable, Decodable {
    /// What its button does: nothing once this version or a newer one is installed.
    public enum Action: String, Sendable, Decodable {
        case install, update, installed
    }

    public let id: String
    public let name: String
    public let summary: String?
    public let category: String?
    /// The developer's verified domain.
    public let domain: String?
    public let rating: Double?
    public let version: String
    /// By their manifest names.
    public let permissions: [String]
    /// The version installed, if any.
    public let installed: String?
    public let action: Action

    /// Its rating out of 5, for the list.
    public var ratingText: String? {
        rating.map { String(localized: "Rated \($0.formatted(.number.precision(.fractionLength(1)))) of 5", bundle: .module) }
    }

    /// The permissions it asks for, for the list.
    public var asks: String? {
        guard !permissions.isEmpty else { return nil }
        let names = permissions.map(PermissionSheet.label).joined(separator: ", ")
        return String(localized: "Asks for: \(names)", bundle: .module)
    }
}

/// The in-app store as the core reports it (`notcho_core::store::StoreView`).
public struct StoreReport: Sendable, Equatable, Decodable {
    public enum State: String, Sendable, Decodable {
        case closed, loading, unavailable, failed, ready
    }

    public let state: State
    /// Why it failed.
    public let error: String?
    /// The marketplace that verified the listings.
    public let marketplace: String?
    public let query: String
    public let category: String?
    public let categories: [String]
    public let listings: [StoreListing]

    /// The core's JSON; `nil` when it doesn't parse.
    public static func parse(json: String) -> StoreReport? {
        try? JSONDecoder().decode(StoreReport.self, from: Data(json.utf8))
    }

    /// Every listing's badge: the marketplace verified it.
    public var badge: String? { marketplace.map { String(localized: "Verified by \($0)", bundle: .module) } }

    /// Why it failed, for the user.
    public var failure: String { String(localized: "The store couldn't load: \(error ?? "")", bundle: .module) }
}

/// Settings → Store (spec §13.6, §15.6), only in notcho: the core fetches, verifies and searches the
/// marketplace's catalog and installs from it; this sends it what the user does.
@MainActor
@Observable
public final class StoreSettingsModel {
    /// The store the core reported last; `nil` until it reports one.
    public var store: StoreReport?

    @ObservationIgnored private let run: @MainActor (CoreCommand) -> Void

    /// `run` sends a command to the core.
    public init(run: @escaping @MainActor (CoreCommand) -> Void) { self.run = run }

    /// The pane appeared: the catalog is fetched unless a fresh one is shown. Try Again too.
    public func open() { run(.openStore) }

    /// The search field has `text`: the core is asked unless it shows that already.
    public func search(_ text: String) {
        guard text != store?.query ?? "" else { return }
        run(.searchStore(text: text, category: store?.category))
    }

    /// Shows only `category`'s listings, or (`nil`) every one.
    public func choose(category: String?) { run(.searchStore(text: store?.query ?? "", category: category)) }

    public func install(_ listing: StoreListing) { run(.installFromStore(plugin: listing.id)) }
}
