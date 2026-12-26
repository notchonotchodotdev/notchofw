import AppKit
import NotchoHostKit
import Sparkle

/// Sparkle 2 behind `AppUpdates`: its standard updater and user interface, which read `SUFeedURL`
/// and `SUPublicEDKey` from the Info.plist and install through its installer service (the App Sandbox).
final class SparkleUpdates: AppUpdates {
    private let controller = SPUStandardUpdaterController(startingUpdater: false, updaterDelegate: nil, userDriverDelegate: nil)

    func start() { controller.startUpdater() }

    func checkForUpdates() {
        // A menu bar app is in the background: Sparkle's window comes to the front with it.
        NSApp.activate()
        controller.checkForUpdates(nil)
    }
}
