import Testing

@testable import NotchoHostKit

private let unsigned = "notcho can't tell who made this plugin or whether it was changed. "

private func request(
    id: UInt64 = 1, permissions: [String] = ["storage", "network"], replacing: String? = nil, downgrade: Bool = false,
    preselected: [String] = [], author: String? = "Ada", fingerprint: String? = nil, marketplace: String? = nil,
    newlySigned: Bool = false, paid: Bool = false
) -> PermissionRequest {
    PermissionRequest(
        id: id, name: "Weather", author: author, version: "2.0.0", permissions: permissions, replacing: replacing,
        downgrade: downgrade, preselected: preselected, fingerprint: fingerprint, marketplace: marketplace,
        newlySigned: newlySigned, paid: paid)
}

@Test func anInstallAsksForEachPermissionUnticked() {
    let sheet = PermissionSheet(request())
    #expect(sheet.title == "Install “Weather” 2.0.0?")
    #expect(sheet.message == "By Ada. \(unsigned)It asks to:")
    #expect(sheet.confirm == "Install")
    #expect(
        sheet.choices == [
            .init(permission: "storage", label: "Keep its own data", checked: false),
            .init(permission: "network", label: "Use the network", checked: false),
        ])
}

@Test func anUpdateWarnsAndPreselectsThePreviousGrants() {
    let sheet = PermissionSheet(request(replacing: "1.0.0", preselected: ["network"]))
    #expect(sheet.title == "Update “Weather” 1.0.0 to 2.0.0?")
    #expect(sheet.message == "By Ada. \(unsigned)This replaces the installed plugin and keeps its data. It asks to:")
    #expect(sheet.confirm == "Update")
    #expect(sheet.choices.map(\.checked) == [false, true])
}

@Test func aDowngradeMustBeConfirmedExplicitly() {
    let sheet = PermissionSheet(request(replacing: "3.0.0", downgrade: true))
    #expect(sheet.title == "Downgrade “Weather” 3.0.0 to 2.0.0?")
    #expect(sheet.message.contains("older than the installed one"))
    #expect(sheet.confirm == "Downgrade")
    #expect(sheet.acknowledgement == "Install the older version anyway")
    #expect(!sheet.mayConfirm(acknowledged: false), "the user must tick the acknowledgement first")
    #expect(sheet.mayConfirm(acknowledged: true))
}

@Test(arguments: [
    (false, "This replaces the installed plugin and keeps its data. "),
    (true, "This version is older than the installed one, which it replaces. "),
])
func anUpdateThatMakesThePluginPaidSaysSoAndThatCancellingKeepsItFree(downgrade: Bool, detail: String) {
    let sheet = PermissionSheet(request(replacing: "1.0.0", downgrade: downgrade, paid: true))
    #expect(
        sheet.message
            == "By Ada. \(unsigned)\(detail)This version needs a license to run. Cancel to keep the free version. It asks to:")
}

@Test(arguments: [nil, "1.0.0"])
func onlyADowngradeAsksForTheAcknowledgement(replacing: String?) {
    let sheet = PermissionSheet(request(replacing: replacing))
    #expect(sheet.acknowledgement == nil)
    #expect(sheet.mayConfirm(acknowledged: false))
}

@Test func noAuthorAndNoPermissions() {
    let sheet = PermissionSheet(request(permissions: [], author: nil))
    #expect(sheet.message == "\(unsigned)It asks for no permissions.")
    #expect(sheet.choices.isEmpty)
}

@Test func aSignedPackageNamesItsDevelopersKey() {
    let sheet = PermissionSheet(request(fingerprint: "3475 0f98 bd59 fcfc"))
    #expect(sheet.message == "By Ada. Verified: signed by its developer (key 3475 0f98 bd59 fcfc). It asks to:")
}

@Test func aCountersignedPackageNamesTheMarketplace() {
    let sheet = PermissionSheet(request(fingerprint: "3475 0f98 bd59 fcfc", marketplace: "notcho marketplace"))
    #expect(
        sheet.message
            == "By Ada. Checked by notcho marketplace and signed by its developer (key 3475 0f98 bd59 fcfc). It asks to:")
}

@Test func anUpdateThatSignsAnUnsignedPluginSaysSo() {
    let sheet = PermissionSheet(request(replacing: "1.0.0", fingerprint: "3475 0f98 bd59 fcfc", newlySigned: true))
    #expect(
        sheet.message
            == "By Ada. Verified: signed by its developer (key 3475 0f98 bd59 fcfc). The installed version isn't signed; from now on, only updates signed with this key can replace it. This replaces the installed plugin and keeps its data. It asks to:"
    )
}

@Test(arguments: [
    ("notch.alert", "Show alerts in the notch"), ("storage", "Keep its own data"), ("network", "Use the network"),
    ("clipboard.read", "Read the clipboard"), ("clipboard.write", "Write to the clipboard"), ("openUrl", "Open links"),
    ("fromTheFuture", "fromTheFuture"),
])
func everyPermissionHasALabel(permission: String, label: String) {
    #expect(PermissionSheet.label(permission) == label)
}

/// A fake of the prompt UI: records what is shown and closed, and answers on demand.
@MainActor
private final class FakeSheets: PermissionSheets {
    var shown: [String] = []
    var closed = 0
    var answer: ((Set<String>?) -> Void)?

    func show(_ sheet: PermissionSheet, answer: @escaping @MainActor (Set<String>?) -> Void) {
        shown.append(sheet.title)
        self.answer = answer
    }

    func close() { closed += 1 }
}

@MainActor
private final class Harness {
    let sheets = FakeSheets()
    var decisions: [String] = []
    /// Shows at once: what waits for another modal is `ModalQueue`'s.
    let modals = ModalQueue { $0() }
    lazy var prompts = PermissionPrompts(sheets: sheets, modals: modals) { [unowned self] in decisions.append($0) }
}

private func titled(_ id: UInt64) -> PermissionRequest {
    PermissionRequest(
        id: id, name: "P\(id)", author: nil, version: "1", permissions: ["storage", "network"], replacing: nil, downgrade: false,
        preselected: [])
}

@MainActor
@Test func theAnswerGrantsWhatWasTickedInTheAskedOrder() {
    let h = Harness()
    h.prompts.ask(titled(1))
    h.sheets.answer?(["network", "storage"])
    #expect(h.decisions == [HostEvents.permissionDecision(requestId: 1, granted: ["storage", "network"])])
}

@MainActor
@Test func aTickedPermissionNotAskedForIsNeverGranted() {
    let h = Harness()
    h.prompts.ask(titled(1))
    h.sheets.answer?(["clipboard.read", "storage"])
    #expect(h.decisions == [HostEvents.permissionDecision(requestId: 1, granted: ["storage"])])
}

@MainActor
@Test func promptsAreShownOneAtATimeInOrder() {
    let h = Harness()
    h.prompts.ask(titled(1))
    h.prompts.ask(titled(2))
    #expect(h.sheets.shown == ["Install “P1” 1?"])
    h.sheets.answer?([])
    #expect(h.sheets.shown == ["Install “P1” 1?", "Install “P2” 1?"])
}

/// Cancelling declines the install, so the core asks the next install of the plugin at once.
@MainActor
@Test func cancellingDeclinesTheInstallAndShowsTheNext() {
    let h = Harness()
    h.prompts.ask(titled(1))
    h.prompts.ask(titled(2))
    h.sheets.answer?(nil)
    #expect(h.decisions == [HostEvents.permissionCancelled(requestId: 1)])
    #expect(h.sheets.shown.count == 2)
}

@MainActor
@Test func aCancelAfterTheCoreDismissedThePromptSendsNothing() {
    let h = Harness()
    h.prompts.ask(titled(1))
    let first = h.sheets.answer
    h.prompts.dismiss(1)
    first?(nil)
    #expect(h.decisions.isEmpty)
}

@MainActor
@Test func aPromptWaitsForAnotherModalToClose() {
    let h = Harness()
    var other: ModalQueue.Turn?
    h.modals.enqueue { other = $0 }
    h.prompts.ask(titled(1))
    #expect(h.sheets.shown.isEmpty)
    h.modals.end(other!)
    #expect(h.sheets.shown == ["Install “P1” 1?"])
    h.prompts.ask(titled(2))
    h.sheets.answer?([])
    #expect(h.sheets.shown.count == 2, "its answer frees the queue")
}

@MainActor
@Test func aPromptDismissedWhileItWaitsNeverShows() {
    let h = Harness()
    var other: ModalQueue.Turn?
    h.modals.enqueue { other = $0 }
    h.prompts.ask(titled(1))
    h.prompts.dismiss(1)
    h.modals.end(other!)
    #expect(h.sheets.shown.isEmpty)
    var next = false
    h.modals.enqueue { _ in next = true }
    #expect(next, "the dismissed prompt holds no turn")
}

@MainActor
@Test func dismissingTheShownPromptClosesItAndShowsTheNext() {
    let h = Harness()
    h.prompts.ask(titled(1))
    h.prompts.ask(titled(2))
    let first = h.sheets.answer
    h.prompts.dismiss(1)
    #expect(h.sheets.closed == 1)
    #expect(h.sheets.shown.count == 2)
    first?(["storage"])
    #expect(h.decisions.isEmpty, "an answer to a dismissed prompt is ignored")
}

@MainActor
@Test func dismissingAQueuedPromptDropsIt() {
    let h = Harness()
    h.prompts.ask(titled(1))
    h.prompts.ask(titled(2))
    h.prompts.ask(titled(3))
    h.prompts.dismiss(2)
    #expect(h.sheets.closed == 0)
    h.sheets.answer?([])
    #expect(h.sheets.shown == ["Install “P1” 1?", "Install “P3” 1?"])
}

@MainActor
@Test func dismissingAnAnsweredOrUnknownPromptDoesNothing() {
    let h = Harness()
    h.prompts.ask(titled(1))
    h.sheets.answer?([])
    h.prompts.dismiss(1)
    h.prompts.dismiss(9)
    #expect(h.sheets.closed == 0)
    #expect(h.decisions.count == 1)
}

@MainActor
@Test func aSecondAnswerToTheSamePromptIsIgnored() {
    let h = Harness()
    h.prompts.ask(titled(1))
    let answer = h.sheets.answer
    answer?([])
    answer?(["storage"])
    #expect(h.decisions.count == 1)
}
