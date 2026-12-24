/// What the system told the host (spec §15.4); the app's notification observers say which.
public enum SystemChange: Sendable {
    case willSleep, didWake, screenLocked, screenUnlocked
    /// The clock was set, or the time zone changed.
    case clockChanged
    /// Displays were added, removed, rearranged or changed resolution.
    case screenParametersChanged
    /// Another space or app became active: a full-screen app may have come or gone.
    case spaceOrAppChanged
}

/// The protocol's `SystemEvent`.
public enum SystemEvent: Sendable, Equatable {
    case willSleep, didWake, screenLocked, screenUnlocked, clockChanged
    case fullScreenChanged(display: String, on: Bool)
}

/// Reads the connected screens and the on-screen windows: an AppKit adapter.
@MainActor
public protocol SystemReadings: Sendable {
    func readScreens() -> [Screen]
    /// On-screen windows, desktop elements left out.
    func readWindows() -> [WindowInfo]
}

/// Turns what the system says into host events (spec §15.4). Sleep, wake, lock, unlock and clock
/// changes are forwarded at once; nothing holds off App Nap, since overdue timers fire on wake
/// (ADR 0004). New screen parameters report the displays when they changed; they, a space change
/// and an app activation re-check full screen, which is reported per display when it changes, so
/// nothing polls (ADR 0003). A display that goes is forgotten.
@MainActor
public final class SystemMonitor {
    private let readings: any SystemReadings
    private let ownPID: Int32
    private let send: @MainActor (String) -> Void
    private var displays: [Display]?
    private var fullScreen: Set<String> = []

    /// `send` gets each host event as protocol JSON.
    public init(readings: any SystemReadings, ownPID: Int32, send: @escaping @MainActor (String) -> Void) {
        self.readings = readings
        self.ownPID = ownPID
        self.send = send
    }

    /// Reports the displays and which are in full screen.
    public func start() {
        handle(.screenParametersChanged)
    }

    public func handle(_ change: SystemChange) {
        switch change {
        case .willSleep: send(HostEvents.system(.willSleep))
        case .didWake: send(HostEvents.system(.didWake))
        case .screenLocked: send(HostEvents.system(.screenLocked))
        case .screenUnlocked: send(HostEvents.system(.screenUnlocked))
        case .clockChanged: send(HostEvents.system(.clockChanged))
        case .screenParametersChanged:
            let screens = readings.readScreens()
            let reported = Displays.report(screens)
            if reported != displays {
                displays = reported
                send(HostEvents.displaysChanged(reported))
            }
            checkFullScreen(screens)
        case .spaceOrAppChanged: checkFullScreen(readings.readScreens())
        }
    }

    private func checkFullScreen(_ screens: [Screen]) {
        let reported = Set((displays ?? []).map(\.id))
        let now = FullScreen.displays(readings.readWindows(), screens: screens, ownPID: ownPID).intersection(reported)
        for id in (displays ?? []).map(\.id) where now.contains(id) != fullScreen.contains(id) {
            send(HostEvents.system(.fullScreenChanged(display: id, on: now.contains(id))))
        }
        fullScreen = now
    }
}
