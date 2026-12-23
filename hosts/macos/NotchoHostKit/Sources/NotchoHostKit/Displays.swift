import CoreGraphics

/// What the host reads from one `NSScreen` and its `CGDisplay`, in AppKit's global space.
public struct Screen: Sendable, Equatable {
    /// The `CGDisplay` UUID: stable across reconnections, so a chosen display is found again.
    public var id: String
    public var frame: CGRect
    public var visibleFrame: CGRect
    public var scale: CGFloat
    public var safeAreaTop: CGFloat
    public var auxiliaryTopLeft: CGRect?
    public var auxiliaryTopRight: CGRect?
    public var isBuiltin: Bool
    /// An iPad used as a display: never gets a notch (spec §15.3).
    public var isSidecar = false
    /// Shows another display's picture: that display's notch stands for both.
    public var mirrorsAnother = false

    public init(
        id: String, frame: CGRect, visibleFrame: CGRect, scale: CGFloat, safeAreaTop: CGFloat,
        auxiliaryTopLeft: CGRect?, auxiliaryTopRight: CGRect?, isBuiltin: Bool
    ) {
        self.id = id
        self.frame = frame
        self.visibleFrame = visibleFrame
        self.scale = scale
        self.safeAreaTop = safeAreaTop
        self.auxiliaryTopLeft = auxiliaryTopLeft
        self.auxiliaryTopRight = auxiliaryTopRight
        self.isBuiltin = isBuiltin
    }
}

/// A display as the core takes it: the protocol's `DisplayInfo` (spec §6.1), which it encodes to.
public struct Display: Sendable, Equatable, Encodable {
    public let id: String
    /// In the core's shared top-left global space.
    public let bounds: CGRect
    public let scale: CGFloat
    /// Display-local; `nil` where the core draws the island.
    public let notch: CGRect?
    public let menuBarHeight: CGFloat
    public let isBuiltin: Bool

    private enum CodingKeys: String, CodingKey {
        case id, bounds, scale, notch, menuBarHeight, isBuiltin
    }

    private enum RectKeys: String, CodingKey {
        case x, y, width, height
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(id, forKey: .id)
        try Self.encode(bounds, in: &container, forKey: .bounds)
        try container.encode(scale, forKey: .scale)
        if let notch {
            try Self.encode(notch, in: &container, forKey: .notch)
        } else {
            try container.encodeNil(forKey: .notch)
        }
        try container.encode(menuBarHeight, forKey: .menuBarHeight)
        try container.encode(isBuiltin, forKey: .isBuiltin)
    }

    /// The protocol's flat rect, `{ x, y, width, height }`, not CoreGraphics' nested arrays.
    private static func encode(
        _ rect: CGRect, in container: inout KeyedEncodingContainer<CodingKeys>, forKey key: CodingKeys
    ) throws {
        var flat = container.nestedContainer(keyedBy: RectKeys.self, forKey: key)
        try flat.encode(rect.minX, forKey: .x)
        try flat.encode(rect.minY, forKey: .y)
        try flat.encode(rect.width, forKey: .width)
        try flat.encode(rect.height, forKey: .height)
    }
}

/// Which screens the host reports (spec §15.3). The core chooses the notch display among them and
/// falls back when it goes, so the host only reports what is connected: never Sidecar, and a
/// mirror set once.
public enum Displays {
    public static func report(_ screens: [Screen]) -> [Display] {
        // AppKit's global origin is the primary display's bottom-left corner.
        let primaryHeight = screens.first { $0.frame.origin == .zero }?.frame.height ?? 0
        return screens.filter { !$0.isSidecar && !$0.mirrorsAnother }.map { screen in
            let menuBar = screen.frame.maxY - screen.visibleFrame.maxY
            return Display(
                id: screen.id,
                bounds: Coordinates.global(screen.frame, primaryHeight: primaryHeight),
                scale: screen.scale,
                notch: NotchGeometry.notch(
                    screenSize: screen.frame.size, safeAreaTop: screen.safeAreaTop,
                    auxiliaryTopLeft: screen.auxiliaryTopLeft, auxiliaryTopRight: screen.auxiliaryTopRight),
                menuBarHeight: min(max(menuBar, 0), screen.frame.height),
                isBuiltin: screen.isBuiltin)
        }
    }
}
