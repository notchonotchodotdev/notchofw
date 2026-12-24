import Foundation
import NotchoCoreFFI

/// Where the ports send their answers: the core's `send`.
public protocol HostEventSink: AnyObject, Sendable {
    func send(event: String) throws
}

extension Core: HostEventSink {}

/// The core as the ports answer it. The core holds the ports, so they hold it weakly through this
/// link, connected once the core is built (spec §14.1); a cycle across the FFI would free neither.
public final class CoreLink: @unchecked Sendable {
    // Guarded by `lock`: connected on one thread, read on the main actor.
    private let lock = NSLock()
    private weak var core: (any HostEventSink)?

    public init() {}

    public func connect(_ core: any HostEventSink) {
        lock.withLock { self.core = core }
    }

    /// Sends a host event. One the core can't take (it is gone, shut down or full) is dropped: the
    /// core times the request out, as it would a host that never answered.
    public func send(_ event: String) {
        let core = lock.withLock { self.core }
        try? core?.send(event: event)
    }
}
