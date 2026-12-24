import Foundation
import NotchoCoreFFI
import NotchoHostKit

/// The developer connection behind Settings → Developer (spec §13.4, ADR 0012): the core's
/// listener, running while the connection is on. Its sessions reach `asked` and `ended` on the
/// main actor; a listener that can't start reaches `failed`. It holds the core weakly: the core
/// holds the settings models, which hold this link.
@MainActor
public final class DeveloperLink: DeveloperConnection {
    public var asked: (@MainActor (DevSession) -> Void)?
    public var ended: (@MainActor (String) -> Void)?
    private weak var core: Core?
    private let folder: String
    private let failed: @MainActor (any Error) -> Void
    private var listener: DeveloperListener?

    /// `folder` is where `developer.json` goes: the app's Application Support folder.
    public init(core: Core, folder: String, failed: @escaping @MainActor (any Error) -> Void) {
        (self.core, self.folder, self.failed) = (core, folder, failed)
    }

    public func start() {
        guard let core else { return }
        let events = Events(
            asked: { [weak self] id, plugin, name in
                onMain { self?.asked?(DevSession(id: id, plugin: plugin, name: name)) }
            },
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

    public func answer(session: String, plugin: String, approved: Bool) {
        listener?.answer(session: session, plugin: plugin, approved: approved)
    }

    public func disconnect(session: String) {
        listener?.disconnect(session: session)
    }
}

/// The listener's sessions, heard on its threads.
private final class Events: DeveloperEvents, Sendable {
    private let onAsked: @Sendable (String, String, String) -> Void
    private let onEnded: @Sendable (String) -> Void

    init(asked: @escaping @Sendable (String, String, String) -> Void, ended: @escaping @Sendable (String) -> Void) {
        (onAsked, onEnded) = (asked, ended)
    }

    func asked(session: String, plugin: String, name: String) { onAsked(session, plugin, name) }
    func ended(session: String) { onEnded(session) }
}
