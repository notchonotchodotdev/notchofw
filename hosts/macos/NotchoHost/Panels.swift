import AppKit
import NotchoHostKit
import SwiftUI

// The notch panels (spec §15.2, §15.5): the raw NSPanel and SwiftUI calls only; where each panel goes and
// what it draws is decided by NotchoHostKit's `NotchPanels`, its key status and keys by `Keyboard`. Covered by the manual QA checklist.

/// One borderless, non-activating panel per display, created the first time it is shown.
final class Panels: PanelHosting, MousePanels, KeyPanels {
    /// A key the key panel of a display got: `true` when it was taken (by `Keyboard`).
    var keyDown: (String, HostKey, KeyModifiers) -> Bool = { _, _, _ in false }
    /// The system took key status from a display's panel.
    var resignedKey: (String) -> Void = { _ in }
    /// A scroll in a display's panel: `true` when it was a page swipe's (by `PageSwipes`).
    var scrolled: (String, SwipePhase, CGFloat, CGFloat) -> Bool = { _, _, _, _ in false }
    /// Where each display's controls send their events, and say a text field took or left focus.
    var controls: (String) -> PanelControls = { _ in
        PanelControls(events: ControlEvents(send: { _ in }, after: { _, _ in }), textFieldFocused: { _ in })
    }
    /// The plugins' images the trees' `Image`s draw.
    var images: ImageStore?
    private var panels: [String: (panel: NotchPanel, notch: NotchModel)] = [:]

    /// The "hide from screen sharing" setting (spec §15.6): left out of screenshots, recordings and
    /// screen sharing. Set from the `hideFromSharing` setting at start and on each change.
    var hidesFromSharing = false {
        didSet {
            for (panel, _) in panels.values { apply(to: panel) }
        }
    }

    func show(display: String, frame: CGRect, look: NotchLook) {
        let (panel, notch) = panels[display] ?? make(display)
        panel.setFrame(frame, display: false)
        switch look.motion {
        case .jump:
            var jump = Transaction()
            jump.disablesAnimations = true
            withTransaction(jump) { notch.look = look }
        case .spring(let response, let dampingFraction):
            withAnimation(.spring(response: response, dampingFraction: dampingFraction)) { notch.look = look }
        case .crossFade:
            withAnimation(.linear(duration: 0.15)) {
                notch.look = look
                notch.fade += 1
            }
        }
        panel.orderFrontRegardless()
    }

    func fill(display: String, content: PanelContent) {
        let (panel, notch) = panels[display] ?? make(display)
        panel.appearance = .notch
        // Trees change with no animation of their own, the slots moving with the shape, except
        // the expanded slot showing another owner, which fades and scales in from the notch.
        guard !content.expandedTransitions(from: notch.content) else {
            return withAnimation(.easeOut(duration: 0.25)) { notch.content = content }
        }
        var still = Transaction()
        still.disablesAnimations = true
        withTransaction(still) { notch.content = content }
    }

    func hide(display: String) {
        panels[display]?.panel.orderOut(nil)
    }

    func takesMouse(display: String, _ takes: Bool) {
        panels[display]?.panel.ignoresMouseEvents = !takes
    }

    func makeKey(display: String) {
        panels[display]?.panel.makeKey()
    }

    func resignKey(display: String) {
        // The panel never activates Notcho, so the app that had the keyboard is still the active
        // one: ordering the panel out and back in hands the keyboard back to that app's key window.
        guard let panel = panels[display]?.panel, panel.isKeyWindow else { return }
        panel.orderOut(nil)
        panel.orderFrontRegardless()
    }

    private func make(_ display: String) -> (panel: NotchPanel, notch: NotchModel) {
        let panel = NotchPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle, .stationary]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.appearance = .notch
        // An agent app is never active: a panel that hid on deactivation would never show.
        panel.hidesOnDeactivate = false
        // Clicks reach the menu bar and windows underneath until the pointer is on the shape (ADR 0002).
        panel.ignoresMouseEvents = true
        // While it takes the mouse, moves over it reach the local monitor.
        panel.acceptsMouseMovedEvents = true
        // A click makes it key only for a control that types; otherwise the core decides (spec §15.2).
        panel.becomesKeyOnlyIfNeeded = true
        panel.keyDown = { [unowned self] event in
            guard let key = HostKey(keyCode: event.keyCode, characters: event.characters) else { return false }
            return keyDown(display, key, KeyModifiers(event.modifierFlags))
        }
        panel.resignedKey = { [unowned self] in resignedKey(display) }
        panel.scrolled = { [unowned self] event in
            // As the fingers move, whatever the scrolling direction setting.
            let sign: CGFloat = event.isDirectionInvertedFromDevice ? 1 : -1
            return scrolled(display, SwipePhase(event), event.scrollingDeltaX * sign, event.scrollingDeltaY * sign)
        }
        apply(to: panel)
        let notch = NotchModel()
        let content = NSHostingView(
            rootView: NotchView(notch: notch).environment(\.controls, controls(display)).environment(\.images, images))
        // The panel's frame is the layout's; the view never resizes it.
        content.sizingOptions = []
        panel.contentView = content
        panels[display] = (panel, notch)
        return (panel, notch)
    }

    private func apply(to panel: NSPanel) {
        panel.sharingType = hidesFromSharing ? .none : .readOnly
    }
}

/// A borderless panel that can become key, and that offers each key to `Keyboard` before its views.
final class NotchPanel: NSPanel {
    var keyDown: (NSEvent) -> Bool = { _ in false }
    var resignedKey: () -> Void = {}
    var scrolled: (NSEvent) -> Bool = { _ in false }

    override var canBecomeKey: Bool { true }

    override func sendEvent(_ event: NSEvent) {
        if event.type == .keyDown, keyDown(event) { return }
        if event.type == .scrollWheel, scrolled(event) { return }
        super.sendEvent(event)
    }

    override func resignKey() {
        super.resignKey()
        resignedKey()
    }
}

extension SwipePhase {
    init(_ event: NSEvent) {
        if !event.momentumPhase.isEmpty {
            self = .momentum
        } else if event.phase.contains(.began) {
            self = .began
        } else if event.phase.contains(.changed) {
            self = .changed
        } else if event.phase.contains(.ended) || event.phase.contains(.cancelled) {
            self = .ended
        } else {
            self = .none
        }
    }
}

extension KeyModifiers {
    init(_ flags: NSEvent.ModifierFlags) {
        self = []
        if flags.contains(.control) { insert(.control) }
        if flags.contains(.option) { insert(.option) }
        if flags.contains(.shift) { insert(.shift) }
        if flags.contains(.command) { insert(.command) }
    }
}

/// What a panel draws; the view redraws when it changes.
@Observable final class NotchModel {
    var look: NotchLook?
    var content = PanelContent()
    /// Bumped to cross-fade to the new look rather than move to it.
    var fade = 0
}

/// The notch, panel-local from the top-left corner like SwiftUI's own space.
struct NotchView: View {
    let notch: NotchModel

    var body: some View {
        ZStack(alignment: .topLeading) {
            if let look = notch.look {
                NotchFill(look: look).id(notch.fade).transition(.opacity)
                SlotsView(content: notch.content, look: look)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

/// The shape filled with the background, stroked with the border, and casting the shadow.
struct NotchFill: View {
    let look: NotchLook

    var body: some View {
        let outline = NotchOutline(look.shape)
        outline.fill(Color(look.background))
            .overlay {
                if let border = look.border { outline.stroke(Color(border.color), lineWidth: border.width) }
            }
            .shadow(color: .black.opacity(Double(look.shadow?.opacity ?? 0)), radius: look.shadow?.radius ?? 0)
    }
}

/// `NotchShape.outline` as a SwiftUI shape whose frame and radii animate together.
nonisolated struct NotchOutline: Shape {
    var frame: CGRect
    var top: CGFloat
    var bottom: CGFloat

    init(_ shape: NotchShape) {
        (frame, top, bottom) = (shape.frame, shape.top, shape.bottom)
    }

    var animatableData: AnimatablePair<CGRect.AnimatableData, AnimatablePair<CGFloat, CGFloat>> {
        get { AnimatablePair(frame.animatableData, AnimatablePair(top, bottom)) }
        set {
            frame.animatableData = newValue.first
            (top, bottom) = (newValue.second.first, newValue.second.second)
        }
    }

    func path(in _: CGRect) -> Path {
        Path(NotchShape(frame: frame, top: top, bottom: bottom).outline)
    }
}

extension Color {
    /// A protocol colour: hex as is, a semantic name as the system colour; an unknown name black.
    init(_ colour: NotchColor) {
        switch colour {
        case .rgba(let red, let green, let blue, let alpha): self.init(.sRGB, red: red, green: green, blue: blue, opacity: alpha)
        case .named(let name): self = Self.named[name] ?? .black
        }
    }

    private static let named: [String: Color] = [
        "primary": .primary, "secondary": .secondary, "tertiary": Color(nsColor: .tertiaryLabelColor), "accent": .accentColor,
        "red": .red, "orange": .orange, "yellow": .yellow, "green": .green, "mint": .mint, "teal": .teal, "cyan": .cyan,
        "blue": .blue, "indigo": .indigo, "purple": .purple, "pink": .pink, "brown": .brown, "gray": .gray, "white": .white,
        "black": .black,
    ]
}
