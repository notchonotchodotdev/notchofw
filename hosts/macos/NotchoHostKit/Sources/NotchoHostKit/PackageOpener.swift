import Foundation

/// The plugin packages the user opens (spec §15.6): double-clicked, dropped on the menu bar item or
/// chosen with Install Plugin…. Each is installed in the order opened; one opened before the core
/// is ready (a double-click that launches the app) waits for it. A file that isn't a package, or
/// one the core refuses at once, is an error notice; the core shows its own for a corrupt package.
@MainActor
public final class PackageOpener {
    public nonisolated static let fileExtension = "notchoplugin"

    private let describe: @MainActor (any Error) -> String
    private let failed: @MainActor (NoticeText) -> Void
    private var waiting: [URL] = []

    /// Starts installing the package at a path (`Core.install`), throwing when it is refused at
    /// once; set once the core is ready.
    public var install: (@MainActor (String) throws -> Void)? {
        didSet { installWaiting() }
    }

    /// `describe` says why `install` refused a package, for the user.
    public init(describe: @escaping @MainActor (any Error) -> String, failed: @escaping @MainActor (NoticeText) -> Void) {
        (self.describe, self.failed) = (describe, failed)
    }

    public nonisolated static func isPackage(_ url: URL) -> Bool {
        url.isFileURL && url.pathExtension.lowercased() == fileExtension
    }

    /// Whether a drag carrying `urls` may drop.
    public nonisolated static func accepts(_ urls: [URL]) -> Bool { urls.contains(where: isPackage) }

    public func open(_ urls: [URL]) {
        for url in urls {
            if Self.isPackage(url) {
                waiting.append(url)
            } else {
                failed(Self.notice(url, String(localized: "it isn't a Notcho plugin (.\(Self.fileExtension)).", bundle: .module)))
            }
        }
        installWaiting()
    }

    private func installWaiting() {
        guard let install else { return }
        while !waiting.isEmpty {
            let url = waiting.removeFirst()
            do { try install(url.path) } catch { failed(Self.notice(url, describe(error))) }
        }
    }

    private static func notice(_ url: URL, _ reason: String) -> NoticeText {
        NoticeText(
            level: .error, plugin: nil,
            message: String(localized: "“\(url.lastPathComponent)” couldn't be installed: \(reason)", bundle: .module))
    }
}
