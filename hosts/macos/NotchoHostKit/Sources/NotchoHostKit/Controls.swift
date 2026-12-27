import Foundation
import Observation

/// A `UiEvent`'s value (spec §10.3): none for `Button.onPress`, true or false for `Toggle`, a
/// number for `Slider`, text for `TextField`.
public enum UiValue: Sendable, Equatable, Encodable {
    case none
    case bool(Bool)
    case number(Double)
    case text(String)

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .none: try container.encodeNil()
        case .bool(let value): try container.encode(value)
        case .number(let value): try container.encode(value)
        case .text(let value): try container.encode(value)
        }
    }
}

/// A controlled input's value type, and the `UiValue` it is sent as.
public protocol UiValueConvertible: Equatable, Sendable {
    var uiValue: UiValue { get }
}

extension Bool: UiValueConvertible {
    public var uiValue: UiValue { .bool(self) }
}

extension Double: UiValueConvertible {
    public var uiValue: UiValue { .number(self) }
}

extension String: UiValueConvertible {
    public var uiValue: UiValue { .text(self) }
}

/// Where a panel's controls send their events: `send` takes host-event JSON for the core, and
/// `after` runs work once on the main actor after a delay in seconds (the main queue in the app, a
/// fake in tests).
public struct ControlEvents: Sendable {
    public typealias Work = @MainActor @Sendable () -> Void

    public let send: @MainActor @Sendable (String) -> Void
    public let after: @MainActor @Sendable (TimeInterval, @escaping Work) -> Void

    public init(
        send: @escaping @MainActor @Sendable (String) -> Void, after: @escaping @MainActor @Sendable (TimeInterval, @escaping Work) -> Void
    ) {
        self.send = send
        self.after = after
    }
}

/// One `Toggle`, `Slider` or `TextField` under the controlled-input rules (spec §10.5). While the
/// user interacts the host owns the value: a drag or an IME composition holds it, and the plugin's
/// value is drawn only from a tree newer than the one the control's last event came from, and not
/// when it is the plugin's late answer to an earlier value than the last one sent. Events carry the
/// revision of the tree they came from (§10.3); a control without the handler sends nothing.
@MainActor @Observable
public final class ControlInput<Value: UiValueConvertible> {
    /// How many unanswered values a control keeps: a plugin that never draws a field back would otherwise
    /// grow the list with every keystroke. The oldest go first; a late answer to one of them then shows as
    /// the plugin's value, until the answers to the newer ones arrive.
    static var unansweredKept: Int { 64 }
    /// `Slider.onChange` goes out at most this often, in seconds.
    public static var throttle: TimeInterval { 1.0 / 30 }

    /// What the control shows.
    public private(set) var value: Value
    @ObservationIgnored private var revision: UInt64
    @ObservationIgnored private var handlers: [String: String]
    @ObservationIgnored private var held = false
    @ObservationIgnored private var lastEvent: UInt64?
    /// The values sent and not yet drawn back, oldest first, none twice in a row, at most `unansweredKept`.
    @ObservationIgnored private var unanswered: [Value] = []
    /// The drag's `onChange` waiting for its flush; a flush scheduled by an earlier one is stale.
    @ObservationIgnored private var pending = false
    @ObservationIgnored private var drags = 0
    @ObservationIgnored private var dragging = false

    public init(_ value: Value, revision: UInt64, handlers: [String: String]) {
        (self.value, self.revision, self.handlers) = (value, revision, handlers)
    }

    /// The plugin drew the control with `value` in the tree at `revision`.
    public func drawn(_ value: Value, revision: UInt64, handlers: [String: String]) {
        (self.revision, self.handlers) = (revision, handlers)
        guard !held, lastEvent.map({ revision > $0 }) ?? true else { return }
        // The first match: a value sent twice waits for the answer to its later sending.
        // shortcut: a plugin whose frames fold an echo away leaves older values here until it draws
        // the latest; upgrade to per-event acknowledgements if that misleads in practice.
        if let at = unanswered.firstIndex(of: value), at + 1 < unanswered.count {
            unanswered.removeFirst(at + 1)
            return
        }
        unanswered.removeAll()
        self.value = value
    }

    /// The user flipped the toggle or typed outside a composition: shown at once, sent as `onChange`.
    public func change(_ value: Value, _ events: ControlEvents) {
        held = false
        self.value = value
        emit("onChange", value.uiValue, events)
    }

    /// Text typed during an IME composition: shown, held, not sent.
    public func compose(_ value: Value) {
        held = true
        self.value = value
    }

    /// The slider moved: held, and `onChange` sent on the trailing edge of the throttle.
    public func drag(_ value: Value, _ events: ControlEvents) {
        held = true
        self.value = value
        guard !pending else { return }
        pending = true
        let drag = drags
        events.after(Self.throttle) { [weak self] in
            guard let self, drag == drags else { return }
            flush(events)
        }
    }

    /// The slider's drag began or ended (`onEditingChanged`); its end commits.
    public func editing(_ editing: Bool, _ events: ControlEvents) {
        dragging = editing
        if !editing { commit(events) }
    }

    /// The slider moved: by a drag (held, `drag`), or by the keyboard or VoiceOver, which never
    /// begin one: then `onChange` and `onCommit` go out at once and nothing is held.
    public func slide(_ value: Value, _ events: ControlEvents) {
        if dragging { return drag(value, events) }
        change(value, events)
        emit("onCommit", value.uiValue, events)
    }

    /// The drag ended: the change still waiting goes out, then `onCommit`, always.
    public func commit(_ events: ControlEvents) {
        held = false
        drags += 1
        flush(events)
        emit("onCommit", value.uiValue, events)
    }

    /// Return outside a composition: `onSubmit` with the text.
    public func submit(_ events: ControlEvents) {
        guard !held else { return }
        emit("onSubmit", value.uiValue, events)
    }

    private func flush(_ events: ControlEvents) {
        guard pending else { return }
        pending = false
        emit("onChange", value.uiValue, events)
    }

    private func emit(_ name: String, _ value: UiValue, _ events: ControlEvents) {
        guard let handler = handlers[name] else { return }
        events.send(HostEvents.uiEvent(revision: revision, handler: handler, value: value))
        lastEvent = revision
        if unanswered.last != self.value { unanswered = unanswered.suffix(Self.unansweredKept - 1) + [self.value] }
    }
}

extension RenderNode {
    /// Whether the control takes input: it has a handler, and isn't a disabled `Pressable` or
    /// `MenuItem`; a `Menu` while it has an item that is. The core drops handler names a component
    /// doesn't take (spec §10.2), so any handler is one of its own.
    public var isEnabled: Bool {
        switch component {
        case .pressable(let pressable) where pressable.disabled: false
        case .menuItem(let item) where item.disabled: false
        case .menu: children.contains { $0.isEnabled }
        default: !handlers.isEmpty
        }
    }

    /// The `onPress` event a press sends at `revision`, or a `MenuItem`'s `onSelect` when chosen;
    /// none while it isn't enabled.
    public func press(revision: UInt64) -> String? {
        let name = if case .menuItem = component { "onSelect" } else { "onPress" }
        guard isEnabled, let handler = handlers[name] else { return nil }
        return HostEvents.uiEvent(revision: revision, handler: handler, value: .none)
    }
}
