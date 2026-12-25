import UserNotifications
import os

/// Where a notice can go (spec §15.6): the system log, a user notification or an alert. The app's
/// adapters are the raw system calls.
@MainActor
public protocol NoticeOutlets: Sendable {
    /// Writes the notice to the system log and the log file.
    func log(_ notice: NoticeText)
    /// Answers with whether the user lets the app post notifications (`UNUserNotificationCenter`).
    func authorization(_ answer: @escaping @MainActor (UNAuthorizationStatus) -> Void)
    /// Asks the user to let the app post notifications, for the notices after this one.
    func requestAuthorization()
    func notify(_ notice: NoticeText)
    /// Shows the notice in an alert, calling `dismissed` once the user closes it.
    func alert(_ notice: NoticeText, dismissed: @escaping @MainActor () -> Void)
}

/// Every notice the user is told, so that none is lost (an install refusal least of all): each is
/// logged, then posted as a notification when the user allows them, or else shown in an alert
/// (asking for notifications while the user hasn't answered). Notices go out in the order posted,
/// one authorization asked at a time, since the system may answer out of order. Alerts wait for
/// `ready`, since a notice may come before the app is up, and for any other modal to close
/// (`ModalQueue`); the notices waiting then show in one alert, so a burst isn't a modal each.
@MainActor
public final class Notices: NoticePosting {
    private let outlets: any NoticeOutlets
    private let modals: ModalQueue
    /// Posted, waiting for the authorization: the first is asked about.
    private var posted: [NoticeText] = []
    private var alerts: [NoticeText] = []
    private var isReady = false
    private var showing = false

    public init(outlets: any NoticeOutlets, modals: ModalQueue) {
        self.outlets = outlets
        self.modals = modals
    }

    public func post(_ notice: NoticeText) {
        outlets.log(notice)
        posted.append(notice)
        if posted.count == 1 { route() }
    }

    private func route() {
        guard let notice = posted.first else { return }
        outlets.authorization { [self] status in
            posted.removeFirst()
            if status == .authorized || status == .provisional {
                outlets.notify(notice)
            } else {
                if status == .notDetermined { outlets.requestAuthorization() }
                alerts.append(notice)
                showNext()
            }
            route()
        }
    }

    /// The app is up: alerts may show.
    public func ready() {
        isReady = true
        showNext()
    }

    private func showNext() {
        guard isReady, !showing, !alerts.isEmpty else { return }
        showing = true
        modals.enqueue { [self] turn in
            let batch = NoticeText(batch: alerts)
            alerts = []
            outlets.alert(batch) { [self] in
                modals.end(turn)
                showing = false
                showNext()
            }
        }
    }
}

extension NoticeLevel {
    /// The system log level a notice of this severity is logged at.
    public var logType: OSLogType {
        switch self {
        case .info: .info
        case .warning: .default
        case .error: .error
        }
    }
}
