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
        let (name, version) = (request.name, request.version)
        var message = request.author.map { String(localized: "By \($0). ", bundle: .module) } ?? ""
        if let replacing = request.replacing, request.downgrade {
            confirm = String(localized: "Downgrade", bundle: .module)
            acknowledgement = String(localized: "Install the older version anyway", bundle: .module)
            title = String(localized: "Downgrade “\(name)” \(replacing) to \(version)?", bundle: .module)
            message += String(localized: "This version is older than the installed one, which it replaces. ", bundle: .module)
        } else if let replacing = request.replacing {
            confirm = String(localized: "Update", bundle: .module)
            acknowledgement = nil
            title = String(localized: "Update “\(name)” \(replacing) to \(version)?", bundle: .module)
            message += String(localized: "This replaces the installed plugin and keeps its data. ", bundle: .module)
        } else {
            confirm = String(localized: "Install", bundle: .module)
            acknowledgement = nil
            title = String(localized: "Install “\(name)” \(version)?", bundle: .module)
        }
        message +=
            request.permissions.isEmpty
            ? String(localized: "It asks for no permissions.", bundle: .module) : String(localized: "It asks to:", bundle: .module)
        self.message = message
        choices = request.permissions.map {
            Choice(permission: $0, label: Self.label($0), checked: request.preselected.contains($0))
        }
    }

    /// Whether the confirming button is enabled: a downgrade only once acknowledged (spec §12.3).
    public func mayConfirm(acknowledged: Bool) -> Bool { acknowledgement == nil || acknowledged }

    /// What a permission lets the plugin do; a name from a newer core is shown as it is.
    /// Settings → Plugins labels its checkboxes with it too.
    public static func label(_ permission: String) -> String {
        switch permission {
        case "notch.alert": String(localized: "Show alerts in the notch", bundle: .module)
        case "storage": String(localized: "Keep its own data", bundle: .module)
        case "network": String(localized: "Use the network", bundle: .module)
        case "clipboard.read": String(localized: "Read the clipboard", bundle: .module)
        case "clipboard.write": String(localized: "Write to the clipboard", bundle: .module)
        case "openUrl": String(localized: "Open links", bundle: .module)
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
