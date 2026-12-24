/// Makes a display's panel key, or gives the keyboard back: an AppKit adapter.
@MainActor
public protocol KeyPanels: AnyObject {
    func makeKey(display: String)
    /// Resigns key status and gives the keyboard back to the app that had it.
    func resignKey(display: String)
}

/// The keyboard of each display's panel (spec §15.2): `KeyFocus` per panel, fed with the core's
/// state frames and the system taking key status; keys of the key panel go to the core.
@MainActor
public final class Keyboard {
    private let panels: any KeyPanels
    private let send: @MainActor (String) -> Void
    private var focus: [String: KeyFocus] = [:]

    /// `send` gets each host event as protocol JSON.
    public init(panels: any KeyPanels, send: @escaping @MainActor (String) -> Void) {
        self.panels = panels
        self.send = send
    }

    /// Takes the `FrameSequencer`'s frames; only state frames say whether a panel is focused.
    public func present(_ frame: Frame) {
        guard case .state = frame.stream, let state = StateFrame(json: frame.json) else { return }
        apply(focus[state.display, default: KeyFocus()].panel(open: state.isOpen, focused: state.focused), state.display)
    }

    /// A `TextField` in `display`'s panel took focus, or let it go.
    public func textField(focused: Bool, display: String) {
        apply(focus[display, default: KeyFocus()].textField(focused: focused), display)
    }

    /// The system took key status from `display`'s panel.
    public func resignedKey(display: String) {
        apply(focus[display, default: KeyFocus()].resignedKey(), display)
    }

    /// A key `display`'s panel got: `true` when it went to the core, `false` to leave it to the view.
    public func pressed(_ key: HostKey, modifiers: KeyModifiers, display: String) -> Bool {
        guard focus[display]?.isKey == true, focus[display]?.route(key) == .core else { return false }
        send(HostEvents.key(key, modifiers: modifiers))
        return true
    }

    private func apply(_ actions: [KeyAction], _ display: String) {
        for action in actions {
            switch action {
            case .becomeKey: panels.makeKey(display: display)
            case .resignKey: panels.resignKey(display: display)
            case .reportFocus(let focused): send(HostEvents.focus(focused))
            }
        }
    }
}
