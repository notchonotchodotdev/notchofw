import Testing

@testable import NotchoHostKit

@MainActor
private final class FakeConnection: DeveloperConnection {
    var calls: [String] = []
    func start() { calls.append("start") }
    func stop() { calls.append("stop") }
    func answer(session: String, plugin: String, approved: Bool) {
        calls.append("\(approved ? "approve" : "deny") \(session) \(plugin)")
    }
    func disconnect(session: String) { calls.append("disconnect \(session)") }
}

private let cli = DevSession(id: "s1", plugin: "dev.weather", name: "Weather")
private let other = DevSession(id: "s2", plugin: "dev.timer", name: "Timer")
/// A second plugin in `cli`'s session, which needs its own approval.
private let second = DevSession(id: "s1", plugin: "com.example.installed", name: "Weather")

@MainActor
private func model(modals: ModalQueue = ModalQueue { $0() }) -> (
    DeveloperSettingsModel, FakeConnection, () -> [CoreCommand], () -> Int
) {
    let connection = FakeConnection()
    var sent: [CoreCommand] = []
    var revealed = 0
    let model = DeveloperSettingsModel(
        connection: connection, modals: modals, run: { sent.append($0) }, revealLogs: { revealed += 1 })
    return (model, connection, { sent }, { revealed })
}

@MainActor
private func connected() -> (DeveloperSettingsModel, FakeConnection) {
    let (model, connection, _, _) = model()
    model.connectionReported(true)
    model.asked(cli)
    model.answer(cli, approved: true)
    model.asked(other)
    connection.calls = []
    return (model, connection)
}

@MainActor
@Test func theToggleSendsTheSettingToTheCore() {
    let (model, _, sent, _) = model()
    #expect(!model.on)
    model.setOn(true)
    model.setOn(false)
    #expect(
        sent() == [
            .setSetting(key: "developerConnection", value: "true"), .setSetting(key: "developerConnection", value: "false"),
        ])
}

@MainActor
@Test func theConnectionListensOnlyWhileTheCoreReportsItOn() {
    let (model, connection, _, _) = model()
    model.connectionReported(false)
    model.connectionReported(true)
    model.connectionReported(true)
    #expect(model.on)
    model.connectionReported(false)
    model.connectionReported(false)
    #expect(!model.on)
    #expect(connection.calls == ["start", "stop"])
}

@MainActor
@Test func aSessionWaitsForApprovalThenIsListed() {
    let (model, connection, _, _) = model()
    model.connectionReported(true)
    model.asked(cli)
    model.asked(other)
    #expect(model.asking == cli)
    model.answer(cli, approved: true)
    #expect(model.approved == [cli])
    #expect(model.asking == other)
    model.answer(other, approved: false)
    #expect(model.approved == [cli])
    #expect(model.asking == nil)
    #expect(connection.calls == ["start", "approve s1 dev.weather", "deny s2 dev.timer"])
}

@MainActor
@Test func eachPluginASessionLoadsIsApprovedOnItsOwn() {
    let (model, connection) = connected()
    model.asked(second)
    #expect(model.asking == other)
    model.answer(other, approved: true)
    #expect(model.asking == second)
    model.answer(second, approved: true)
    #expect(model.approved == [cli, other, second])
    #expect(connection.calls == ["approve s2 dev.timer", "approve s1 com.example.installed"])
    model.disconnect(cli)
    #expect(model.approved == [other])
    #expect(connection.calls.last == "disconnect s1")
}

@MainActor
@Test func aSessionAskingWhileOffIsDenied() {
    let (model, connection, _, _) = model()
    model.asked(cli)
    #expect(model.asking == nil)
    #expect(connection.calls == ["deny s1 dev.weather"])
}

@MainActor
@Test func answeringASessionNoLongerAskingDoesNothing() {
    let (model, connection) = connected()
    model.answer(cli, approved: true)
    model.ended(other.id)
    model.answer(other, approved: true)
    #expect(connection.calls.isEmpty)
    #expect(model.approved == [cli])
}

@MainActor
@Test func turningTheConnectionOffDisconnectsEverySession() {
    let (model, connection) = connected()
    model.connectionReported(false)
    #expect(connection.calls == ["stop"])
    #expect(model.approved.isEmpty)
    #expect(model.asking == nil)
}

@MainActor
@Test func aListenerThatFailsToStartTurnsTheConnectionOff() {
    let (model, connection, sent, _) = model()
    model.connectionReported(true)
    model.failed()
    #expect(!model.on)
    #expect(connection.calls == ["start", "stop"])
    #expect(sent() == [.setSetting(key: "developerConnection", value: "false")])
    // The core then reports it off: nothing more happens.
    model.connectionReported(false)
    #expect(connection.calls == ["start", "stop"])
}

@MainActor
@Test func anApprovedSessionCanBeDisconnected() {
    let (model, connection) = connected()
    model.disconnect(cli)
    #expect(connection.calls == ["disconnect s1"])
    #expect(model.approved.isEmpty)
    #expect(model.asking == other)
}

@MainActor
@Test func aSessionThatEndsLeavesTheList() {
    let (model, _) = connected()
    model.ended(cli.id)
    model.ended("unknown")
    #expect(model.approved.isEmpty)
    #expect(model.asking == other)
}

@MainActor
@Test func revealLogsOpensThem() {
    let (model, _, _, revealed) = model()
    model.revealLogs()
    #expect(revealed() == 1)
}

/// The approval alert is a modal like a notice's or a permission prompt (spec §15.6): it waits
/// for the one up, and the next waits for the approvals to be answered.
@MainActor
@Test func theApprovalWaitsForTheModalUp() {
    let modals = ModalQueue { $0() }
    var other: ModalQueue.Turn?
    let up = modals.enqueue { _ in }
    let (model, _, _, _) = model(modals: modals)
    var presented = 0
    model.presented = { presented += 1 }
    model.connectionReported(true)
    model.asked(cli)
    model.asked(second)
    #expect(model.asking == nil)
    #expect(presented == 0)
    modals.end(up)
    #expect(model.asking == cli)
    #expect(presented == 1, "Settings opens on Developer once, for the approvals in a row")
    modals.enqueue { other = $0 }
    model.answer(cli, approved: true)
    #expect(model.asking == second)
    #expect(other == nil)
    model.answer(second, approved: false)
    #expect(model.asking == nil)
    #expect(other != nil, "the next modal shows once none is waiting")
}

/// The turn ends with the approvals however they go: the session ends or the connection turns off.
@MainActor
@Test(arguments: [true, false])
func theApprovalsTurnEndsWhenTheyAreDropped(off: Bool) {
    let modals = ModalQueue { $0() }
    let (model, _, _, _) = model(modals: modals)
    model.connectionReported(true)
    model.asked(cli)
    var next: ModalQueue.Turn?
    modals.enqueue { next = $0 }
    if off { model.connectionReported(false) } else { model.ended(cli.id) }
    #expect(model.asking == nil)
    #expect(next != nil)
    model.connectionReported(true)
    model.asked(other)
    #expect(model.asking == nil, "waits for the modal now up")
    modals.end(next!)
    #expect(model.asking == other)
}
