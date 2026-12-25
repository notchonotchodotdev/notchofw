/// The one-screen onboarding (spec §15.6): shown once at launch while the `onboarded` setting is
/// off, which "Got it" turns on. The setting is in the settings file, so deleting that file shows it
/// again.
@MainActor
public final class Onboarding {
    private let show: @MainActor () -> Void
    private let run: @MainActor (CoreCommand) -> Void
    private var shown = false

    /// `show` puts the onboarding on screen; `run` sends the setting to the core.
    public init(show: @escaping @MainActor () -> Void, run: @escaping @MainActor (CoreCommand) -> Void) {
        (self.show, self.run) = (show, run)
    }

    /// The core reported `settings`: shows the onboarding the first time they say the user wasn't onboarded.
    public func reported(_ settings: HostSettings) {
        guard !settings.onboarded, !shown else { return }
        shown = true
        show()
    }

    /// The user dismissed it.
    public func gotIt() {
        run(.setSetting(key: "onboarded", value: "true"))
    }
}
