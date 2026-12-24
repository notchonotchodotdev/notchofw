import AppKit
import NotchoHostKit

// The mouse monitors of ADR 0002: the raw NSEvent wiring only; `Mouse` decides. No tracking areas.
// Covered by the manual QA checklist, not by tests.

/// Sends every move, drag and left press to `mouse` for the app's lifetime: the global monitors
/// see them over other apps (no Accessibility permission needed), the local ones over our panels.
func monitorMouse(_ mouse: Mouse) {
    let moves: NSEvent.EventTypeMask = [.mouseMoved, .leftMouseDragged]
    _ = NSEvent.addGlobalMonitorForEvents(matching: moves) { _ in
        MainActor.assumeIsolated { mouse.moved(to: NSEvent.mouseLocation) }
    }
    _ = NSEvent.addLocalMonitorForEvents(matching: moves) { event in
        mouse.moved(to: NSEvent.mouseLocation)
        return event
    }
    _ = NSEvent.addGlobalMonitorForEvents(matching: .leftMouseDown) { _ in
        MainActor.assumeIsolated { mouse.pressed(at: NSEvent.mouseLocation) }
    }
    _ = NSEvent.addLocalMonitorForEvents(matching: .leftMouseDown) { event in
        mouse.pressed(at: NSEvent.mouseLocation)
        return event
    }
}
