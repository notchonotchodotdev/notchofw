import Testing
import UserNotifications
import os

@testable import NotchoHostKit

@MainActor
private final class FakeOutlets: NoticeOutlets {
    var status: UNAuthorizationStatus = .authorized
    /// Holds each authorization answer until `answer()`, as the system's asynchronous one.
    var held = false
    var pending: [@MainActor (UNAuthorizationStatus) -> Void] = []
    var logged: [NoticeText] = []
    var notified: [NoticeText] = []
    var requests = 0
    var alerts: [NoticeText] = []
    var dismiss: [@MainActor () -> Void] = []

    func log(_ notice: NoticeText) { logged.append(notice) }

    func authorization(_ answer: @escaping @MainActor (UNAuthorizationStatus) -> Void) {
        if held { pending.append(answer) } else { answer(status) }
    }

    func requestAuthorization() { requests += 1 }
    func notify(_ notice: NoticeText) { notified.append(notice) }

    func alert(_ notice: NoticeText, dismissed: @escaping @MainActor () -> Void) {
        alerts.append(notice)
        dismiss.append(dismissed)
    }

    func answer() {
        let answers = pending
        pending = []
        for answer in answers { answer(status) }
    }

    /// Answers the latest question first, as the system may.
    func answerNewestFirst() {
        while let answer = pending.popLast() { answer(status) }
    }
}

private let refused = NoticeText(level: .error, plugin: nil, message: "“a.notchoplugin” couldn't be installed")
private let other = NoticeText(level: .warning, plugin: "com.example.a", message: "b")

@MainActor
private func notices(_ status: UNAuthorizationStatus, ready: Bool = true) -> (Notices, FakeOutlets) {
    let outlets = FakeOutlets()
    outlets.status = status
    let notices = Notices(outlets: outlets, modals: ModalQueue { $0() })
    if ready { notices.ready() }
    return (notices, outlets)
}

@Test(arguments: [UNAuthorizationStatus.authorized, .provisional, .denied, .notDetermined])
@MainActor func everyNoticeIsLoggedWhateverTheUserSees(status: UNAuthorizationStatus) {
    let (notices, outlets) = notices(status, ready: false)
    notices.post(refused)
    #expect(outlets.logged == [refused])
}

@Test(arguments: [UNAuthorizationStatus.authorized, .provisional])
@MainActor func aNoticeIsANotificationWhenTheyAreAllowed(status: UNAuthorizationStatus) {
    let (notices, outlets) = notices(status)
    notices.post(refused)
    #expect(outlets.notified == [refused])
    #expect(outlets.alerts.isEmpty)
    #expect(outlets.requests == 0)
}

@Test @MainActor func aNoticeIsAnAlertWhenNotificationsAreDenied() {
    let (notices, outlets) = notices(.denied)
    notices.post(refused)
    #expect(outlets.alerts == [refused])
    #expect(outlets.notified.isEmpty)
    #expect(outlets.requests == 0)
}

@Test @MainActor func aNoticeIsAnAlertWhileTheUserHasNotAnsweredAndNotificationsAreAskedFor() {
    let (notices, outlets) = notices(.notDetermined)
    notices.post(refused)
    #expect(outlets.alerts == [refused])
    #expect(outlets.notified.isEmpty)
    #expect(outlets.requests == 1)
}

@Test @MainActor func severalAlertsAreShownOneAtATimeInOrder() {
    let (notices, outlets) = notices(.denied)
    notices.post(refused)
    notices.post(other)
    #expect(outlets.alerts == [refused])
    outlets.dismiss[0]()
    #expect(outlets.alerts == [refused, other])
    outlets.dismiss[1]()
    #expect(outlets.alerts == [refused, other])
}

@Test @MainActor func anAlertPostedAfterTheLastIsDismissedShowsAtOnce() {
    let (notices, outlets) = notices(.denied)
    notices.post(refused)
    outlets.dismiss[0]()
    notices.post(other)
    #expect(outlets.alerts == [refused, other])
}

@Test @MainActor func alertsBeforeTheAppIsUpWaitForIt() {
    let (notices, outlets) = notices(.denied, ready: false)
    notices.post(refused)
    notices.post(other)
    #expect(outlets.alerts.isEmpty)
    #expect(outlets.logged == [refused, other])
    notices.ready()
    #expect(outlets.alerts == [NoticeText(batch: [refused, other])], "in one alert")
}

@Test @MainActor func notificationsDoNotWaitForTheApp() {
    let (notices, outlets) = notices(.authorized, ready: false)
    notices.post(refused)
    #expect(outlets.notified == [refused])
}

@Test @MainActor func readyTwiceShowsNothingTwice() {
    let (notices, outlets) = notices(.denied)
    notices.post(refused)
    notices.ready()
    #expect(outlets.alerts == [refused])
}

@Test @MainActor func aNoticeIsLoggedBeforeTheSystemAnswers() {
    let outlets = FakeOutlets()
    outlets.held = true
    outlets.status = .denied
    let notices = Notices(outlets: outlets, modals: ModalQueue { $0() })
    notices.ready()
    notices.post(refused)
    #expect(outlets.logged == [refused])
    #expect(outlets.alerts.isEmpty)
    outlets.answer()
    #expect(outlets.alerts == [refused])
}

@Test @MainActor func noticesReachTheUserInTheOrderPostedWhateverOrderTheSystemAnswersIn() {
    let outlets = FakeOutlets()
    outlets.held = true
    outlets.status = .denied
    let notices = Notices(outlets: outlets, modals: ModalQueue { $0() })
    notices.ready()
    notices.post(refused)
    notices.post(other)
    outlets.answerNewestFirst()
    outlets.answerNewestFirst()
    #expect(outlets.alerts == [refused])
    outlets.dismiss[0]()
    #expect(outlets.alerts == [refused, other])
}

@Test func aNoticeIsLoggedAtItsSeverity() {
    #expect(NoticeLevel.info.logType == .info)
    #expect(NoticeLevel.warning.logType == .default)
    #expect(NoticeLevel.error.logType == .error)
}

@Test func aNoticeKeepsItsSeverity() {
    #expect(refused.level == .error)
    #expect(other.level == .warning)
}

private func warning(_ n: Int) -> NoticeText { NoticeText(level: .warning, plugin: "com.example.p\(n)", message: "disabled") }

/// A burst (plugins disabled at load) is one alert, not one modal each.
@Test @MainActor func noticesWaitingTogetherShowInOneAlert() {
    let (notices, outlets) = notices(.denied, ready: false)
    notices.post(other)
    notices.post(refused)
    notices.ready()
    #expect(outlets.alerts == [NoticeText(batch: [other, refused])])
    #expect(outlets.alerts.first?.title == "notcho error", "titled by the most serious")
    #expect(outlets.alerts.first?.body == "com.example.a: b\n“a.notchoplugin” couldn't be installed")
    #expect(outlets.alerts.first?.subtitle == nil)
}

@Test @MainActor func noticesPostedWhileAnAlertIsUpShowTogetherAfterIt() {
    let (notices, outlets) = notices(.denied)
    notices.post(refused)
    notices.post(warning(1))
    notices.post(warning(2))
    #expect(outlets.alerts == [refused], "one notice is its own alert")
    outlets.dismiss[0]()
    #expect(outlets.alerts == [refused, NoticeText(batch: [warning(1), warning(2)])])
    #expect(outlets.alerts.last?.title == "notcho warning")
}

@Test @MainActor func aLongBurstListsTheFirstTenAndCountsTheRest() {
    let (notices, outlets) = notices(.denied, ready: false)
    for n in 1...20 { notices.post(warning(n)) }
    notices.ready()
    let lines = (1...10).map { "com.example.p\($0): disabled" } + ["And 10 more, in notcho's log."]
    #expect(outlets.alerts.map(\.body) == [lines.joined(separator: "\n")])
    #expect(outlets.logged.count == 20, "every one is logged")
}

/// A notice that comes while a permission prompt (or the Open panel) is up waits for it to close.
@Test @MainActor func aNoticeWaitsForAnotherModalToClose() {
    let outlets = FakeOutlets()
    outlets.status = .denied
    let modals = ModalQueue { $0() }
    let notices = Notices(outlets: outlets, modals: modals)
    notices.ready()
    var prompt: ModalQueue.Turn?
    modals.enqueue { prompt = $0 }
    notices.post(refused)
    notices.post(other)
    #expect(outlets.alerts.isEmpty)
    modals.end(prompt!)
    #expect(outlets.alerts == [NoticeText(batch: [refused, other])], "what came meanwhile shows together")
    var next = false
    modals.enqueue { _ in next = true }
    #expect(!next, "the alert holds the turn while it is up")
    outlets.dismiss[0]()
    #expect(next)
}
