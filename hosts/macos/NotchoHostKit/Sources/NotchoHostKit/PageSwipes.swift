import CoreGraphics

/// Where a scroll event is in its gesture, as AppKit's phases say it: a trackpad swipe begins,
/// changes and ends; momentum follows it; a mouse wheel has no phase.
public enum SwipePhase: Sendable {
    case began, changed, ended, momentum, none

    /// From an event's flags: whether it has a momentum phase, and whether its phase holds
    /// `.began`, `.changed`, or `.ended` or `.cancelled`.
    public init(momentum: Bool, began: Bool, changed: Bool, ended: Bool) {
        if momentum {
            self = .momentum
        } else if began {
            self = .began
        } else if changed {
            self = .changed
        } else if ended {
            self = .ended
        } else {
            self = .none
        }
    }
}

/// Turns the open panel's page with a horizontal two-finger swipe (spec §9.2), sent to the core as
/// the arrow key it stands for, so the core keeps the page order and stops at the ends: fingers
/// moving left show the next page, right the previous one. One page per swipe; a mostly vertical
/// gesture stays with the content (a `List` scrolls). The content sees every gesture begin and end
/// and its moves until the page turns, so a gesture that turns out vertical reaches it whole.
@MainActor
public final class PageSwipes {
    /// How far the fingers move sideways before the page turns.
    static let distance: CGFloat = 40

    private enum Gesture {
        case tracking(dx: CGFloat, dy: CGFloat)
        case turned
        case vertical
    }

    private let send: @MainActor (String) -> Void
    private var open: Set<String> = []
    private var gestures: [String: Gesture] = [:]

    /// `send` gets each host event as protocol JSON.
    public init(send: @escaping @MainActor (String) -> Void) {
        self.send = send
    }

    /// Takes the `FrameSequencer`'s frames; only state frames say whether a panel is open.
    public func present(_ frame: Frame) {
        guard case .state = frame.stream, let state = StateFrame(json: frame.json) else { return }
        if state.isOpen { open.insert(state.display) } else { open.remove(state.display) }
    }

    /// A scroll's deltas as the fingers move (`dx` positive right, `dy` down), whatever the
    /// scrolling direction setting: AppKit reports them reversed unless `invertedFromDevice`.
    nonisolated public static func fingers(dx: CGFloat, dy: CGFloat, invertedFromDevice: Bool) -> (CGFloat, CGFloat) {
        invertedFromDevice ? (dx, dy) : (-dx, -dy)
    }

    /// A scroll in `display`'s panel, `dx` positive as the fingers move right, `dy` down: `true`
    /// when it is a page swipe's, which the content then doesn't get.
    public func scrolled(display: String, _ phase: SwipePhase, dx: CGFloat, dy: CGFloat) -> Bool {
        switch (phase, gestures[display]) {
        case (.began, _) where open.contains(display):
            gestures[display] = .tracking(dx: 0, dy: 0)
            _ = track(display, dx: dx, dy: dy)
            return false
        case (.changed, .tracking):
            return track(display, dx: dx, dy: dy)
        case (.changed, .turned):
            return true
        case (.ended, _):
            gestures[display] = nil
            return false
        default:
            return false
        }
    }

    private func track(_ display: String, dx: CGFloat, dy: CGFloat) -> Bool {
        guard case .tracking(let x, let y) = gestures[display] else { return false }
        let (x2, y2) = (x + dx, y + dy)
        if abs(y2) > abs(x2) {
            gestures[display] = .vertical
            return false
        }
        guard abs(x2) >= Self.distance else {
            gestures[display] = .tracking(dx: x2, dy: y2)
            return false
        }
        gestures[display] = .turned
        send(HostEvents.key(x2 < 0 ? .right : .left, modifiers: []))
        return true
    }
}
