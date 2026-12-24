import CoreGraphics

/// Switches a panel between taking the mouse and letting it through: an AppKit adapter.
@MainActor
public protocol MousePanels: AnyObject {
    func takesMouse(display: String, _ takes: Bool)
}

/// Hover, clicks and click-through from the event monitors (ADR 0002). Every move and press comes
/// in, in AppKit's global space; `ClickThrough` decides, so a panel is switched and the core told
/// `enter` or `exit` only when the answer changes. On the shape, moves and clicks go to its notch;
/// a press anywhere else is a click outside every notch drawn.
@MainActor
public final class Mouse {
    /// The connected screens, in AppKit's global space; set again when they change.
    public var screens: [Screen] = []

    private let panels: any MousePanels
    private let send: @MainActor (String) -> Void
    private var tracker = ClickThrough()

    /// `send` gets each host event as protocol JSON.
    public init(panels: any MousePanels, send: @escaping @MainActor (String) -> Void) {
        self.panels = panels
        self.send = send
    }

    public func moved(to location: CGPoint) {
        guard let pointer = track(location) else { return }
        send(HostEvents.pointer(display: pointer.display, .move(pointer.location)))
    }

    public func pressed(at location: CGPoint) {
        guard let pointer = track(location) else {
            for display in tracker.drawn { send(HostEvents.pointer(display: display, .clickOutside)) }
            return
        }
        send(HostEvents.pointer(display: pointer.display, .click(pointer.location)))
    }

    /// The shape `display`'s notch is moving to, `nil` once nothing is drawn there.
    public func shapeChanged(display: String, to shape: NotchShape?) {
        apply(tracker.shapeChanged(display: display, to: shape))
    }

    /// The display the pointer at `location` is on, if any.
    public func display(at location: CGPoint) -> String? {
        screens.first { contains($0.frame, location) }?.id
    }

    /// Where `location` is, and the pointer when it is on a shape.
    private func track(_ location: CGPoint) -> Pointer? {
        let pointer = screens.first { contains($0.frame, location) }.map {
            Pointer(display: $0.id, location: Coordinates.local(location, in: $0.frame))
        }
        apply(tracker.pointerMoved(to: pointer))
        return pointer.flatMap { tracker.isOver(display: $0.display) ? $0 : nil }
    }

    /// Half-open the core's way round (spec §6.1): the top edge is in, where a pointer pushed
    /// against the menu bar sits, and the bottom edge out.
    private func contains(_ frame: CGRect, _ point: CGPoint) -> Bool {
        point.x >= frame.minX && point.x < frame.maxX && point.y > frame.minY && point.y <= frame.maxY
    }

    private func apply(_ changes: [Change]) {
        for change in changes {
            panels.takesMouse(display: change.display, change.isOver)
            send(HostEvents.pointer(display: change.display, change.isOver ? .enter : .exit))
        }
    }
}
