import CoreGraphics

/// The panels the notches are drawn in, one per display (spec §15.2): an AppKit adapter.
@MainActor
public protocol PanelHosting: AnyObject {
    /// Shows `display`'s panel at `frame`, in AppKit's global space, with `shape` drawn in it,
    /// panel-local from its top-left corner.
    func show(display: String, frame: CGRect, shape: NotchShape)
    func hide(display: String)
}

/// Places a panel on each display the core sends state frames for (ADR 0002): a strip across the
/// top of the display, as tall as the largest expanded panel and its shadow, so the shape moves
/// inside it and the panel itself never moves. Its top-left corner is the display's, so the shape
/// is drawn display-local. Every screen-parameter change places each panel again.
@MainActor
public final class NotchPanels {
    /// The largest expanded panel (360 pt, spec §9.1) and the largest shadow under it (64 pt).
    static let height: CGFloat = 424

    private let screens: @MainActor () -> [Screen]
    private let host: any PanelHosting
    private let shapeChanged: @MainActor (String, NotchShape?) -> Void
    private var frames: [String: StateFrame] = [:]

    /// `shapeChanged` gets each display's shape as it is drawn, `nil` once hidden, for `Mouse`.
    public init(
        screens: @escaping @MainActor () -> [Screen], host: any PanelHosting,
        shapeChanged: @escaping @MainActor (String, NotchShape?) -> Void
    ) {
        self.screens = screens
        self.host = host
        self.shapeChanged = shapeChanged
    }

    /// Takes the `FrameSequencer`'s frames: state frames move their display's panel, render frames
    /// are the renderer's. A state frame that can't be read is dropped.
    public func present(_ frame: Frame) {
        guard case .state = frame.stream, let state = StateFrame(json: frame.json) else { return }
        frames[state.display] = state
        place(state, on: screens())
    }

    /// Displays were added, removed, rearranged or resized.
    // shortcut: a display the core stops using while still connected keeps its last frame, as no
    // frame says so; upgrade when the core sends a hidden frame for a display it drops (NOT-296).
    public func screensChanged() {
        let screens = screens()
        for display in frames.keys.sorted() {
            place(frames[display]!, on: screens)
        }
    }

    private func place(_ state: StateFrame, on screens: [Screen]) {
        // Reported displays only: never Sidecar, nor a screen mirroring another (spec §15.3).
        guard let display = Displays.report(screens).first(where: { $0.id == state.display }),
            let screen = screens.first(where: { $0.id == state.display }),
            let shape = state.shape(on: display.bounds)
        else {
            host.hide(display: state.display)
            return shapeChanged(state.display, nil)
        }
        let height = min(Self.height, screen.frame.height)
        let panel = CGRect(x: screen.frame.minX, y: screen.frame.maxY - height, width: screen.frame.width, height: height)
        host.show(display: state.display, frame: panel, shape: shape)
        shapeChanged(state.display, shape)
    }
}
