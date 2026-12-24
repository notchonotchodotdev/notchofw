import CoreGraphics
import Foundation
import Observation

/// Plugins' decoded images by plugin and `src`, as the core's `Presenter::image` hands them over
/// (spec §10.5), for `Image` nodes to draw; one not here yet is a placeholder. It keeps the core's
/// budget of decoded bytes and evicts as the core's cache does, the least recently put or shown
/// first, because the core sends each image once: one the host dropped while the core still caches
/// it would stay a placeholder. Observed, so views redraw when an image arrives or goes.
@MainActor @Observable
public final class ImageStore {
    /// The core's `IMAGE_CACHE_BYTES`.
    public static let budget = 24 * 1024 * 1024

    private struct Key: Hashable {
        let plugin: String
        let src: String
    }

    private var images: [Key: CGImage] = [:]
    /// Least recently used first.
    @ObservationIgnored private var recent: [Key] = []
    @ObservationIgnored private var used = 0
    @ObservationIgnored private let budget: Int

    public init(budget: Int = ImageStore.budget) {
        self.budget = budget
    }

    /// `width` × `height` pixels of 8-bit RGBA, row by row and not premultiplied, as the core
    /// decodes them; `nil` unless the bytes are exactly that many.
    public nonisolated static func pixels(width: Int, height: Int, rgba: Data) -> CGImage? {
        guard width > 0, height > 0, rgba.count.isMultiple(of: 4), width.multipliedReportingOverflow(by: height) == (rgba.count / 4, false),
            let provider = CGDataProvider(data: rgba as CFData)
        else { return nil }
        return CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
            space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }

    public func image(plugin: String, src: String) -> CGImage? {
        images[Key(plugin: plugin, src: src)]
    }

    /// Keeps `image` as `plugin`'s from `src`, replacing an older one, evicting the least recently
    /// used until it fits. One larger than the whole budget isn't kept.
    public func put(_ image: CGImage, plugin: String, src: String) {
        let key = Key(plugin: plugin, src: src)
        remove { $0 == key }
        let size = Self.size(image)
        guard size <= budget else { return }
        while used + size > budget {
            let oldest = recent[0]
            remove { $0 == oldest }
        }
        images[key] = image
        recent.append(key)
        used += size
    }

    /// `plugin` drew a frame showing `srcs`: they are now the most recently used.
    public func shown(plugin: String, srcs: [String]) {
        for key in srcs.map({ Key(plugin: plugin, src: $0) }) {
            guard let index = recent.firstIndex(of: key) else { continue }
            recent.append(recent.remove(at: index))
        }
    }

    /// Drops every image of `plugin`, which unloaded.
    public func forget(plugin: String) {
        remove { $0.plugin == plugin }
    }

    private func remove(where matches: (Key) -> Bool) {
        for key in recent where matches(key) {
            used -= Self.size(images.removeValue(forKey: key)!)
        }
        recent.removeAll(where: matches)
    }

    private static func size(_ image: CGImage) -> Int { image.width * image.height * 4 }
}
