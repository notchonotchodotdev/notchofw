import AppKit
import NotchoHostKit

// What the system says, for NotchoHostKit's SystemMonitor (spec §15.4): the raw reads and
// notification wiring only. Covered by the manual QA checklist, not by tests.

struct SystemReader: SystemReadings {
    func readScreens() -> [Screen] { Screen.connected }

    /// No extra permission: owners, layers and bounds come without Screen Recording (ADR 0003).
    func readWindows() -> [WindowInfo] {
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]
        return (list ?? []).compactMap(WindowInfo.init)
    }
}

/// Forwards the notifications that matter to `monitor`, `panels` and `mouse` for the app's lifetime;
/// nothing polls.
func observeSystem(_ monitor: SystemMonitor, panels: NotchPanels, mouse: Mouse) {
    let workspace = NSWorkspace.shared.notificationCenter
    let distributed = DistributedNotificationCenter.default()
    let local = NotificationCenter.default
    let observed: [(NotificationCenter, Notification.Name, SystemChange)] = [
        (workspace, NSWorkspace.willSleepNotification, .willSleep),
        (workspace, NSWorkspace.didWakeNotification, .didWake),
        (workspace, NSWorkspace.activeSpaceDidChangeNotification, .spaceOrAppChanged),
        (workspace, NSWorkspace.didActivateApplicationNotification, .spaceOrAppChanged),
        (distributed, Notification.Name("com.apple.screenIsLocked"), .screenLocked),
        (distributed, Notification.Name("com.apple.screenIsUnlocked"), .screenUnlocked),
        (local, .NSSystemClockDidChange, .clockChanged),
        (local, .NSSystemTimeZoneDidChange, .clockChanged),
        (local, NSApplication.didChangeScreenParametersNotification, .screenParametersChanged),
    ]
    for (center, name, change) in observed {
        _ = center.addObserver(forName: name, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { monitor.handle(change) }
        }
    }
    // S-1: a panel keeps its frame across a display change unless it is placed again.
    _ = local.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main) { _ in
        MainActor.assumeIsolated {
            mouse.screens = Screen.connected
            panels.screensChanged()
        }
    }
}

/// Watches light and dark mode for the app's lifetime.
@MainActor private var colorSchemeObservation: NSKeyValueObservation?

/// Sends the system's appearance (spec §15.5) now, and again whenever Reduce Motion, Increase
/// Contrast, the locale, the languages or light and dark mode change, for the app's lifetime.
func observeAppearance(send: @escaping @MainActor (String) -> Void) {
    let report: @MainActor @Sendable () -> Void = {
        let workspace = NSWorkspace.shared
        let locale = Locale.autoupdatingCurrent
        let languages = Locale.preferredLanguages
        send(
            HostEvents.appearanceChanged(
                reduceMotion: workspace.accessibilityDisplayShouldReduceMotion,
                increaseContrast: workspace.accessibilityDisplayShouldIncreaseContrast, locale: locale.identifier(.bcp47),
                // The renderer's rule, so the core and the trees agree on the direction.
                rightToLeft: rightToLeft(language: languages.first), languages: languages,
                dark: NSApp.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua))
    }
    report()
    let changes: [(NotificationCenter, Notification.Name)] = [
        (NSWorkspace.shared.notificationCenter, NSWorkspace.accessibilityDisplayOptionsDidChangeNotification),
        (NotificationCenter.default, NSLocale.currentLocaleDidChangeNotification),
    ]
    for (center, name) in changes {
        _ = center.addObserver(forName: name, object: nil, queue: .main) { _ in MainActor.assumeIsolated { report() } }
    }
    // The app's appearance follows the system's once it has changed, unlike the theme notification.
    colorSchemeObservation = NSApp.observe(\.effectiveAppearance) { _, _ in MainActor.assumeIsolated { report() } }
}
