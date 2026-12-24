import Foundation
import NotchoCoreFFI
import NotchoHostKit

/// The developer connection behind Settings → Developer (spec §13.4, ADR 0012): the core's
/// listener, running while the connection is on. Its sessions reach `asked` and `ended` on the
/// main actor; a listener that can't start reaches `failed`.
@MainActor
public final class DeveloperLink: DeveloperConnection {
    public var asked: (@MainActor (DevSession) -> Void)?
    public var ended: (@MainActor (String) -> Void)?
    private let core: Core
    private let folder: String
    private let failed: @MainActor (any Error) -> Void
    private var listener: DeveloperListener?

    /// `folder` is where `developer.json` goes: the app's Application Support folder.
    public init(core: Core, folder: String, failed: @escaping @MainActor (any Error) -> Void) {
        (self.core, self.folder, self.failed) = (core, folder, failed)
    }

    public func start() {
        let events = Events(
            asked: { [weak self] id, name in onMain { self?.asked?(DevSession(id: id, name: name)) } },
            ended: { [weak self] id in onMain { self?.ended?(id) } })
        do {
            listener = try DeveloperListener.start(folder: folder, core: core, events: events)
        } catch {
            failed(error)
        }
    }

    public func stop() {
        listener?.stop()
        listener = nil
    }

    public func answer(session: String, approved: Bool) {
        listener?.answer(session: session, approved: approved)
    }

    public func disconnect(session: String) {
        listener?.disconnect(session: session)
    }
}

/// The listener's sessions, heard on its threads.
private final class Events: DeveloperEvents, Sendable {
    private let onAsked: @Sendable (String, String) -> Void
    private let onEnded: @Sendable (String) -> Void

    init(asked: @escaping @Sendable (String, String) -> Void, ended: @escaping @Sendable (String) -> Void) {
        (onAsked, onEnded) = (asked, ended)
    }

    func asked(session: String, name: String) { onAsked(session, name) }
    func ended(session: String) { onEnded(session) }
}
