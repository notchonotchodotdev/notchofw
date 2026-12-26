/// What the app shell needs of its update framework, Sparkle 2 (ADR 0030), which the app target wraps
/// so the tests use a fake. Sparkle reads the feed and the key from the Info.plist itself.
@MainActor
public protocol AppUpdates: AnyObject {
    /// Starts checking the feed on Sparkle's schedule; the first launch after the second asks the user first.
    func start()
    /// Checks the feed now and shows Sparkle's prompt: the update to install, or that the app is up to date.
    func checkForUpdates()
}

/// A standalone app's updates (spec §15.8): its release build updates itself from the Sparkle feed
/// `notcho build --app` wrote into its Info.plist from `app.updates`. notcho.app updates another way
/// (spec §2), and a development build never updates, so neither has one.
@MainActor
public final class Updater {
    private let updates: AppUpdates

    /// Makes and starts the updates with `make`, or `nil` when the app has none: notcho.app, a
    /// development build, or an Info.plist (`info`) without both `SUFeedURL` and `SUPublicEDKey`.
    public init?(mode: AppMode, info: [String: Any]?, make: () -> AppUpdates) {
        // not localized: Info.plist keys
        guard !mode.managesPlugins, !mode.isDevelopmentBuild, info?["SUFeedURL"] is String, info?["SUPublicEDKey"] is String else {
            return nil
        }
        updates = make()
        updates.start()
    }

    /// Checks for an update now and prompts the user to install it: the menu's Check for Updates…,
    /// and the hosting handoff when the other app runs a newer notcho (spec §15.8).
    public func promptToUpdate() { updates.checkForUpdates() }
}
