import AppKit
import NotchoHostKit

extension Screen {
    /// What NotchoHostKit needs to know of `screen`; `nil` for one with no display ID.
    init?(_ screen: NSScreen) {
        guard let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID,
            let uuid = CGDisplayCreateUUIDFromDisplayID(number)?.takeRetainedValue(),
            let id = CFUUIDCreateString(nil, uuid) as String?
        else { return nil }
        self.init(
            id: id, frame: screen.frame, visibleFrame: screen.visibleFrame, scale: screen.backingScaleFactor,
            safeAreaTop: screen.safeAreaInsets.top, auxiliaryTopLeft: screen.auxiliaryTopLeftArea,
            auxiliaryTopRight: screen.auxiliaryTopRightArea, isBuiltin: CGDisplayIsBuiltin(number) != 0)
        mirrorsAnother = CGDisplayMirrorsDisplay(number) != kCGNullDirectDisplay
        // shortcut: Sidecar isn't detected (no public API tells it apart), so an iPad display gets a notch; upgrade when NOT-127's QA shows it.
    }

    /// The connected screens, in NSScreen order.
    static var connected: [Screen] { NSScreen.screens.compactMap(Screen.init) }
}
