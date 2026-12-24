import Observation

/// One `notcho dev --app` session (spec §13.4): `name` is what it side-loads, for the user.
public struct DevSession: Sendable, Equatable, Identifiable {
    public let id: String
    public let name: String

    public init(id: String, name: String) { (self.id, self.name) = (id, name) }
}

/// The developer connection's listener on `127.0.0.1` (spec §13.4): an adapter. It tells
/// `DeveloperSettingsModel` when a session asks (`asked`) and when one ends (`ended`).
@MainActor
public protocol DeveloperConnection: AnyObject {
    /// Listens and writes `developer.json`.
    func start()
    /// Closes every session and the listener and deletes `developer.json`.
    func stop()
    func answer(session: String, approved: Bool)
    func disconnect(session: String)
}

/// Settings → Developer (spec §15.6): the developer connection, the sessions waiting for approval
/// and the approved ones, and Reveal Logs. The connection listens while the core reports the
/// `developerConnection` setting on, so the menu bar's Developer Mode drives it too.
@MainActor
@Observable
public final class DeveloperSettingsModel {
    /// The `developerConnection` setting as the core reported it last.
    public private(set) var on = false
    /// The approved sessions, in the order they were approved.
    public private(set) var approved: [DevSession] = []
    private var waiting: [DevSession] = []

    @ObservationIgnored private let connection: any DeveloperConnection
    @ObservationIgnored private let run: @MainActor (CoreCommand) -> Void
    @ObservationIgnored private let reveal: @MainActor () -> Void

    /// `run` sends a change to the core; `revealLogs` shows the app's logs.
    public init(
        connection: any DeveloperConnection, run: @escaping @MainActor (CoreCommand) -> Void,
        revealLogs: @escaping @MainActor () -> Void
    ) {
        (self.connection, self.run, reveal) = (connection, run, revealLogs)
    }

    /// The session whose approval the user is asked for, the earliest first.
    public var asking: DevSession? { waiting.first }

    public func setOn(_ on: Bool) { run(.setSetting(key: "developerConnection", value: on ? "true" : "false")) }

    /// The core reported the setting: turning off disconnects every session.
    public func connectionReported(_ on: Bool) {
        guard on != self.on else { return }
        self.on = on
        if on { return connection.start() }
        (approved, waiting) = ([], [])
        connection.stop()
    }

    /// A session's first connection; one arriving after the connection turned off is denied.
    public func asked(_ session: DevSession) {
        guard on else { return connection.answer(session: session.id, approved: false) }
        waiting.append(session)
    }

    public func answer(_ session: DevSession, approved yes: Bool) {
        guard let index = waiting.firstIndex(of: session) else { return }
        waiting.remove(at: index)
        if yes { approved.append(session) }
        connection.answer(session: session.id, approved: yes)
    }

    public func disconnect(_ session: DevSession) {
        approved.removeAll { $0 == session }
        connection.disconnect(session: session.id)
    }

    /// The connection closed: the CLI quit or lost the socket.
    public func ended(_ session: String) {
        approved.removeAll { $0.id == session }
        waiting.removeAll { $0.id == session }
    }

    public func revealLogs() { reveal() }
}
