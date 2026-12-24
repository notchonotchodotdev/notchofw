import CoreGraphics

/// A window in `CGWindowListCopyWindowInfo`'s list: its bounds in CoreGraphics' global space (the
/// primary display's top-left corner, y down), the core's global space too.
public struct WindowInfo: Sendable, Equatable {
    public let ownerPID: Int32
    public let ownerName: String
    public let layer: Int
    public let bounds: CGRect

    public init(ownerPID: Int32, ownerName: String, layer: Int, bounds: CGRect) {
        self.ownerPID = ownerPID
        self.ownerName = ownerName
        self.layer = layer
        self.bounds = bounds
    }

    /// An entry of the window list; `nil` without its owner, layer or bounds.
    public init?(_ entry: [String: Any]) {
        guard let pid = (entry["kCGWindowOwnerPID"] as? Int).flatMap(Int32.init(exactly:)),
            let layer = entry["kCGWindowLayer"] as? Int,
            let bounds = entry["kCGWindowBounds"] as? [String: Any],
            let rect = CGRect(dictionaryRepresentation: bounds as CFDictionary)
        else { return nil }
        self.init(ownerPID: pid, ownerName: entry["kCGWindowOwnerName"] as? String ?? "", layer: layer, bounds: rect)
    }
}

/// Which displays show a full-screen app (spec §15.4, ADR 0003): one an on-screen, layer-0 window
/// covers whole, owned by neither notcho nor the Window Server (which shows one for a few ms when a
/// full-screen app quits). A zoomed window leaves the menu bar, so it doesn't count.
public enum FullScreen {
    public static func displays(_ windows: [WindowInfo], screens: [Screen], ownPID: Int32) -> Set<String> {
        guard let primaryHeight = screens.first(where: { $0.frame.origin == .zero })?.frame.height else { return [] }
        // not localized: the system's window owner, as it names itself
        let apps = windows.filter { $0.layer == 0 && $0.ownerPID != ownPID && $0.ownerName != "Window Server" }
        return Set(
            screens.filter { screen in
                let frame = Coordinates.global(screen.frame, primaryHeight: primaryHeight)
                return apps.contains { $0.bounds.contains(frame) }
            }.map(\.id))
    }
}
