import CoreGraphics

/// The physical notch from what `NSScreen` reports (spec §15.3): as tall as the top safe-area
/// inset, between the unobscured areas left and right of it. Recomputed on every screen-parameter
/// change, so resolution modes such as "More Space" come in already scaled.
public enum NotchGeometry {
    /// The notch, display-local, or `nil` for a display without one: the core then draws the
    /// island. Values the core would refuse (spec §6.1) count as no notch too.
    public static func notch(
        screenSize: CGSize, safeAreaTop: CGFloat, auxiliaryTopLeft: CGRect?, auxiliaryTopRight: CGRect?
    ) -> CGRect? {
        guard safeAreaTop > 0, safeAreaTop <= screenSize.height, let left = auxiliaryTopLeft, let right = auxiliaryTopRight
        else { return nil }
        // The areas start at the screen's edges, so their widths place the notch, centred or not.
        let width = screenSize.width - left.width - right.width
        guard width > 0 else { return nil }
        return CGRect(x: left.width, y: 0, width: width, height: safeAreaTop)
    }
}
