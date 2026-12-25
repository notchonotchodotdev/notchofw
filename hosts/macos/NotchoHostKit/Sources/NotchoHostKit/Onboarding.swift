/// The one-screen onboarding (spec §15.6): shown once at launch while the `onboarded` setting is
/// off, which "Got it" turns on. The setting is in the settings file, so deleting that file shows it
/// again. The app offers its bundled plugins once the user is onboarded, so their permission prompt
/// follows the onboarding instead of covering it.
@MainActor
public final class Onboarding {
    private let show: @MainActor () -> Void
    private let run: @MainActor (CoreCommand) -> Void
    private let done: @MainActor () -> Void
    private var shown = false
    private var finished = false

    /// `show` puts the onboarding on screen; `run` sends the setting to the core; `done` runs once
    /// per launch, when the user is or becomes onboarded.
    public init(
        show: @escaping @MainActor () -> Void, run: @escaping @MainActor (CoreCommand) -> Void,
        done: @escaping @MainActor () -> Void
    ) {
        (self.show, self.run, self.done) = (show, run, done)
    }

    /// The core reported `settings`: shows the onboarding the first time they say the user wasn't
    /// onboarded, or is done if they say the user was.
    public func reported(_ settings: HostSettings) {
        if settings.onboarded {
            finish()
        } else if !shown {
            shown = true
            show()
        }
    }

    /// The user dismissed it.
    public func gotIt() {
        run(.setSetting(key: "onboarded", value: "true"))
        finish()
    }

    private func finish() {
        guard !finished else { return }
        finished = true
        done()
    }
}
