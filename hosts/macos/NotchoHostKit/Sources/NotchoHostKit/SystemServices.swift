import Foundation

/// The system services the host ports use, each an AppKit adapter in the app (spec §3.3, §15.1).
/// They run on the main actor.

/// The general pasteboard's plain text (`NSPasteboard`).
@MainActor
public protocol TextPasteboard: Sendable {
    func readText() -> String?
    func writeText(_ text: String)
}

/// Opens a URL in the user's default app for it (`NSWorkspace`).
@MainActor
public protocol URLOpening: Sendable {
    func open(_ url: URL)
}

/// Shows the user a notice (`UNUserNotificationCenter`).
@MainActor
public protocol NoticePosting: Sendable {
    func post(_ notice: NoticeText)
}
