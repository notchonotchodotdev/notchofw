import AppKit
import NotchoHostKit
import UserNotifications
import os

// The system services behind the host ports: the raw AppKit calls only, each decision made in
// NotchoHostKit (spec §3.3). Covered by the manual QA checklist, not by tests.

struct SystemPasteboard: TextPasteboard {
    func readText() -> String? { NSPasteboard.general.string(forType: .string) }

    func writeText(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }
}

struct Workspace: URLOpening {
    func open(_ url: URL) { NSWorkspace.shared.open(url) }
}

/// Where notices go, which `Notices` decides: the system log, user notifications, an alert.
struct NoticeSystem: NoticeOutlets {
    func log(_ notice: NoticeText) {
        // Public, under the plugin's category when it is about one, as `SystemLog` writes its logs.
        Logger(subsystem: "dev.notchonotcho.notcho", category: notice.subtitle ?? "notices").log(
            level: notice.level.logType, "\(notice.title, privacy: .public): \(notice.body, privacy: .public)")
    }

    func authorization(_ answer: @escaping @MainActor (UNAuthorizationStatus) -> Void) {
        Task { answer(await UNUserNotificationCenter.current().notificationSettings().authorizationStatus) }
    }

    func requestAuthorization() {
        Task { _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert]) }
    }

    func notify(_ notice: NoticeText) {
        let content = UNMutableNotificationContent()
        content.title = notice.title
        content.subtitle = notice.subtitle ?? ""
        content.body = notice.body
        let request = UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil)
        Task { try? await UNUserNotificationCenter.current().add(request) }
    }

    func alert(_ notice: NoticeText, dismissed: @escaping @MainActor () -> Void) {
        // Out of the caller's turn: the modal loop runs until the user closes the alert.
        DispatchQueue.main.async {
            let alert = NSAlert()
            alert.messageText = notice.title
            alert.informativeText = [notice.subtitle, notice.body].compactMap { $0 }.joined(separator: "\n\n")
            NSApp.activate()
            _ = alert.runModal()
            dismissed()
        }
    }
}

/// The permission prompt as an alert with one checkbox per permission; a downgrade's confirming
/// button is enabled only while its acknowledgement is ticked.
@MainActor
final class AlertSheets: PermissionSheets {
    private var turns = ModalTurns()
    private var shown: NSAlert?

    func show(_ sheet: PermissionSheet, answer: @escaping @MainActor (Set<String>?) -> Void) {
        let alert = NSAlert()
        alert.messageText = sheet.title
        alert.informativeText = sheet.message
        alert.addButton(withTitle: sheet.confirm)
        alert.addButton(withTitle: "Cancel")
        let boxes = sheet.choices.map { choice in
            let box = NSButton(checkboxWithTitle: choice.label, target: nil, action: nil)
            box.state = choice.checked ? .on : .off
            box.identifier = NSUserInterfaceItemIdentifier(choice.permission)
            return box
        }
        let acknowledgement = sheet.acknowledgement.map {
            NSButton(checkboxWithTitle: $0, target: nil, action: #selector(Toggle.toggled))
        }
        // The checkbox holds its target weakly; the show below holds `toggle`.
        let toggle = acknowledgement.map { box in
            let confirm = alert.buttons[0]
            confirm.isEnabled = sheet.mayConfirm(acknowledged: false)
            let toggle = Toggle { confirm.isEnabled = sheet.mayConfirm(acknowledged: box.state == .on) }
            box.target = toggle
            return toggle
        }
        let views = boxes + (acknowledgement.map { [$0] } ?? [])
        if !views.isEmpty {
            let stack = NSStackView(views: views)
            stack.orientation = .vertical
            stack.alignment = .leading
            stack.frame.size = stack.fittingSize
            alert.accessoryView = stack
        }
        // Out of the caller's turn: the modal loop runs until the user answers or `close` stops it.
        let ticket = turns.ticket()
        DispatchQueue.main.async { [self] in
            guard turns.mayRun(ticket) else { return }
            NSApp.activate()
            shown = alert
            let response = withExtendedLifetime(toggle) { alert.runModal() }
            shown = nil
            guard response == .alertFirstButtonReturn else { return answer(nil) }
            answer(Set(boxes.filter { $0.state == .on }.compactMap { $0.identifier?.rawValue }))
        }
    }

    func close() {
        turns.close()
        // Only this prompt's alert: an Open panel may be the modal window. `abortModal` stops the
        // loop without waiting for an event, as a call from outside the alert needs.
        if let shown, NSApp.modalWindow === shown.window { NSApp.abortModal() }
    }

    /// The acknowledgement checkbox's action.
    private final class Toggle: NSObject {
        let changed: () -> Void
        init(_ changed: @escaping () -> Void) { self.changed = changed }
        @objc func toggled() { changed() }
    }
}
