import AppKit
import NotchoHostKit
import SwiftUI

// The notch panels (spec §15.2): the raw NSPanel and SwiftUI calls only; where each panel goes and
// what it draws is decided by NotchoHostKit's `NotchPanels`. Covered by the manual QA checklist.

/// One borderless, non-activating panel per display, created the first time it is shown.
final class Panels: PanelHosting, MousePanels {
    private var panels: [String: (panel: NSPanel, notch: NotchModel)] = [:]

    /// The "hide from screen sharing" setting (spec §15.6): left out of screenshots, recordings and
    /// screen sharing.
    var hidesFromSharing = false {
        didSet {
            for (panel, _) in panels.values { apply(to: panel) }
        }
    }

    func show(display: String, frame: CGRect, shape: NotchShape) {
        let (panel, notch) = panels[display] ?? make(display)
        panel.setFrame(frame, display: false)
        notch.shape = shape
        panel.orderFrontRegardless()
    }

    func hide(display: String) {
        panels[display]?.panel.orderOut(nil)
    }

    func takesMouse(display: String, _ takes: Bool) {
        panels[display]?.panel.ignoresMouseEvents = !takes
    }

    private func make(_ display: String) -> (panel: NSPanel, notch: NotchModel) {
        let panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle, .stationary]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.appearance = NSAppearance(named: .darkAqua)
        // An agent app is never active: a panel that hid on deactivation would never show.
        panel.hidesOnDeactivate = false
        // Clicks reach the menu bar and windows underneath until the pointer is on the shape (ADR 0002).
        panel.ignoresMouseEvents = true
        // While it takes the mouse, moves over it reach the local monitor.
        panel.acceptsMouseMovedEvents = true
        apply(to: panel)
        let notch = NotchModel()
        panel.contentView = NSHostingView(rootView: NotchView(notch: notch))
        panels[display] = (panel, notch)
        return (panel, notch)
    }

    private func apply(to panel: NSPanel) {
        panel.sharingType = hidesFromSharing ? .none : .readOnly
    }
}

/// What a panel draws; the view redraws when it changes.
@Observable final class NotchModel {
    var shape: NotchShape?
}

/// The notch shape, panel-local from the top-left corner like SwiftUI's own space.
struct NotchView: View {
    let notch: NotchModel

    var body: some View {
        if let shape = notch.shape {
            Path(shape.outline).fill(.black)
        }
    }
}
