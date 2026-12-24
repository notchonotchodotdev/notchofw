/// What the core asks the user before an install (spec §12.3): the prompter port's request, with
/// permissions by their manifest names.
public struct PermissionRequest: Sendable, Equatable {
    public let id: UInt64
    public let name: String
    public let author: String?
    public let version: String
    public let permissions: [String]
    /// The installed version an update replaces.
    public let replacing: String?
    /// The new version is lower than the installed one.
    public let downgrade: Bool
    /// Shown already granted: on an update, the previous grants still asked for.
    public let preselected: [String]

    public init(
        id: UInt64, name: String, author: String?, version: String, permissions: [String], replacing: String?,
        downgrade: Bool, preselected: [String]
    ) {
        self.id = id
        self.name = name
        self.author = author
        self.version = version
        self.permissions = permissions
        self.replacing = replacing
        self.downgrade = downgrade
        self.preselected = preselected
    }
}

/// The permission prompt as shown: one checkbox per permission, ticked only when preselected, so
/// the user grants each one themselves.
public struct PermissionSheet: Sendable, Equatable {
    public struct Choice: Sendable, Equatable {
        public let permission: String
        public let label: String
        public let checked: Bool
    }

    public let title: String
    public let message: String
    /// The confirming button's title.
    public let confirm: String
    public let choices: [Choice]
    /// What the user ticks before a downgrade can be confirmed; `nil` for anything else.
    public let acknowledgement: String?

    public init(_ request: PermissionRequest) {
        let name = "“\(request.name)”"
        var message = request.author.map { "By \($0). " } ?? ""
        if let replacing = request.replacing {
            confirm = request.downgrade ? "Downgrade" : "Update"
            acknowledgement = request.downgrade ? "Install the older version anyway" : nil
            title = "\(confirm) \(name) \(replacing) to \(request.version)?"
            message +=
                request.downgrade
                ? "This version is older than the installed one, which it replaces. "
                : "This replaces the installed plugin and keeps its data. "
        } else {
            confirm = "Install"
            acknowledgement = nil
            title = "Install \(name) \(request.version)?"
        }
        message += request.permissions.isEmpty ? "It asks for no permissions." : "It asks to:"
        self.message = message
        choices = request.permissions.map {
            Choice(permission: $0, label: Self.label($0), checked: request.preselected.contains($0))
        }
    }

    /// Whether the confirming button is enabled: a downgrade only once acknowledged (spec §12.3).
    public func mayConfirm(acknowledged: Bool) -> Bool { acknowledgement == nil || acknowledged }

    /// What a permission lets the plugin do; a name from a newer core is shown as it is.
    static func label(_ permission: String) -> String {
        switch permission {
        case "notch.alert": "Show alerts in the notch"
        case "storage": "Keep its own data"
        case "network": "Use the network"
        case "clipboard.read": "Read the clipboard"
        case "clipboard.write": "Write to the clipboard"
        case "openUrl": "Open links"
        default: permission
        }
    }
}

/// The prompt UI: an AppKit adapter.
@MainActor
public protocol PermissionSheets: Sendable {
    /// Shows `sheet`; `answer` gets the permissions ticked, or `nil` if the user cancelled. A sheet
    /// shown out of the caller's turn checks `ModalTurns` first.
    func show(_ sheet: PermissionSheet, answer: @escaping @MainActor (Set<String>?) -> Void)
    /// Closes the sheet shown, without an answer.
    func close()
}

/// The permission prompts the core asks for, shown one at a time in the order asked. An answer
/// grants what was ticked of what was asked, in the asked order; cancelling declines the install.
/// A prompt the core dismisses closes, or leaves the queue, and a late answer to it is ignored.
@MainActor
public final class PermissionPrompts {
    private let sheets: any PermissionSheets
    private let send: @MainActor (String) -> Void
    private var queued: [PermissionRequest] = []
    private var shown: UInt64?

    /// `send` gets each answer as the host event JSON `Core.send` takes.
    public init(sheets: any PermissionSheets, send: @escaping @MainActor (String) -> Void) {
        self.sheets = sheets
        self.send = send
    }

    public func ask(_ request: PermissionRequest) {
        queued.append(request)
        showNext()
    }

    public func dismiss(_ id: UInt64) {
        if shown == id {
            shown = nil
            sheets.close()
            showNext()
        } else {
            queued.removeAll { $0.id == id }
        }
    }

    private func showNext() {
        guard shown == nil, !queued.isEmpty else { return }
        let request = queued.removeFirst()
        shown = request.id
        sheets.show(PermissionSheet(request)) { [weak self] ticked in
            guard let self, shown == request.id else { return }
            shown = nil
            send(
                ticked.map { HostEvents.permissionDecision(requestId: request.id, granted: request.permissions.filter($0.contains)) }
                    ?? HostEvents.permissionCancelled(requestId: request.id))
            showNext()
        }
    }
}

/// Lets a sheet shown out of the caller's turn be closed before its turn comes: `close` cancels
/// every show still waiting, so a prompt dismissed right after it was asked never appears.
public struct ModalTurns: Sendable {
    private var closes = 0

    public init() {}

    /// Taken when the show is asked for.
    public func ticket() -> Int { closes }

    public mutating func close() { closes += 1 }

    /// Whether the show holding `ticket` may still run: nothing was closed since it was taken.
    public func mayRun(_ ticket: Int) -> Bool { ticket == closes }
}
