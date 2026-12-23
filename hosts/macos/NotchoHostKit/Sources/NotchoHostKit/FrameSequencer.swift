import Foundation

/// The stream a frame belongs to (spec §5.1 rule 4): state frames per display, render frames per
/// plugin.
public enum FrameStream: Hashable, Sendable {
    case state(display: String)
    case render(plugin: String)
}

/// A frame as the core's `Presenter` port hands it over: protocol JSON, with its stream and
/// sequence number read from it.
public struct Frame: Sendable, Equatable {
    public let stream: FrameStream
    public let seq: UInt64
    public let json: String

    public init(stream: FrameStream, seq: UInt64, json: String) {
        self.stream = stream
        self.seq = seq
        self.json = json
    }

    /// A `StateFrame`; `nil` if its JSON has no `seq` and `display`.
    public init?(state json: String) {
        guard let header = Self.header(json), let display = header.display else { return nil }
        self.init(stream: .state(display: display), seq: header.seq, json: json)
    }

    /// A `RenderFrame`; `nil` if its JSON has no `seq` and `plugin`.
    public init?(render json: String) {
        guard let header = Self.header(json), let plugin = header.plugin else { return nil }
        self.init(stream: .render(plugin: plugin), seq: header.seq, json: json)
    }

    private struct Header: Decodable {
        let seq: UInt64
        let display: String?
        let plugin: String?
    }

    private static func header(_ json: String) -> Header? {
        try? JSONDecoder().decode(Header.self, from: Data(json.utf8))
    }
}

/// The protocol's `FrameGate`: applies a frame only if it is newer than the last one applied in its
/// stream, so a frame overtaken on the way never undoes a newer one. A stream's first is applied.
public struct FrameGate: Sendable {
    private var applied: [FrameStream: UInt64] = [:]

    public init() {}

    public mutating func accept(_ stream: FrameStream, seq: UInt64) -> Bool {
        if let last = applied[stream], seq <= last { return false }
        applied[stream] = seq
        return true
    }
}

/// Takes frames on the core's thread and delivers them on the main actor in the order they came,
/// stale ones dropped. A burst costs one hop to the main queue, not one per frame: the first frame
/// queued schedules a drain, which takes every frame queued by then.
public final class FrameSequencer: @unchecked Sendable {
    // `queued` and `draining` are guarded by `lock`; `gate` is only touched on the main actor.
    private let lock = NSLock()
    private var queued: [Frame] = []
    private var draining = false
    private var gate = FrameGate()
    private let deliver: @MainActor @Sendable (Frame) -> Void

    public init(deliver: @escaping @MainActor @Sendable (Frame) -> Void) {
        self.deliver = deliver
    }

    /// From any thread; returns at once.
    public func submit(_ frame: Frame) {
        let schedule = lock.withLock {
            queued.append(frame)
            defer { draining = true }
            return !draining
        }
        if schedule {
            DispatchQueue.main.async { MainActor.assumeIsolated { self.drain() } }
        }
    }

    @MainActor private func drain() {
        let frames = lock.withLock {
            draining = false
            defer { queued = [] }
            return queued
        }
        for frame in frames where gate.accept(frame.stream, seq: frame.seq) {
            deliver(frame)
        }
    }
}
