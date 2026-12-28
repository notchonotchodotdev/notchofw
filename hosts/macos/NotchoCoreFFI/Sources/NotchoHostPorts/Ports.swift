import Foundation
import NotchoCoreFFI
import NotchoHostKit

// The host ports the core calls (spec §6, §14.1), over `NotchoHostKit`'s system services. The core
// calls them on its own thread; each returns at once and does its work on the main actor.

/// Runs `body` on the main actor, after everything sent there before it. Separate
/// `Task { @MainActor in … }`s aren't guaranteed to run in order; a write then a read of the
/// clipboard, or a prompt then its dismissal, must.
func onMain(_ body: @escaping @MainActor @Sendable () -> Void) {
    DispatchQueue.main.async { MainActor.assumeIsolated(body) }
}

/// Frames go through the `FrameSequencer`, which hops to the main actor once per burst. A frame
/// without its header is logged and dropped. Images are made on the core's thread and kept in
/// `images` until the core forgets them; pixels of the wrong size are logged and dropped.
public final class PresenterPort: Presenter, Sendable {
    private let frames: FrameSequencer
    private let images: ImageStore
    private let log: any LogPort

    public init(log: any LogPort, images: ImageStore, deliver: @escaping @MainActor @Sendable (Frame) -> Void) {
        frames = FrameSequencer(deliver: deliver)
        self.images = images
        self.log = log
    }

    public func applyState(frame: String) {
        guard let parsed = Frame(state: frame) else { return dropped("state", "display", frame) }
        frames.submit(parsed)
    }

    public func render(frame: String) {
        guard let parsed = Frame(render: frame) else { return dropped("render", "plugin", frame) }
        frames.submit(parsed)
    }

    public func image(plugin: String, src: String, width: UInt32, height: UInt32, rgba: Data) {
        guard let image = ImageStore.pixels(width: Int(width), height: Int(height), rgba: rgba) else {
            return log.log(
                // not localized: a log line
                level: .error, plugin: nil, message: "\(plugin)'s image \(src) dropped: \(width) × \(height) px but \(rgba.count) bytes")
        }
        onMain { [images] in images.put(image, plugin: plugin, src: src) }
    }

    public func forgetImages(plugin: String) {
        onMain { [images] in images.forget(plugin: plugin) }
    }

    private func dropped(_ kind: String, _ key: String, _ frame: String) {
        // not localized: a log line
        log.log(level: .error, plugin: nil, message: "a \(kind) frame without seq and \(key) dropped: \(frame)")
    }
}

public final class ClipboardPort: Clipboard, Sendable {
    private let core: CoreLink
    private let pasteboard: any TextPasteboard

    public init(core: CoreLink, pasteboard: any TextPasteboard) {
        self.core = core
        self.pasteboard = pasteboard
    }

    public func readText(requestId: UInt64) {
        onMain { [core, pasteboard] in core.send(HostEvents.clipboardText(requestId: requestId, text: pasteboard.readText())) }
    }

    public func writeText(text: String) {
        onMain { [pasteboard] in pasteboard.writeText(text) }
    }
}

public final class UrlOpenerPort: UrlOpener, Sendable {
    private let opener: any URLOpening

    public init(opener: any URLOpening) {
        self.opener = opener
    }

    public func openUrl(url: String) {
        guard let url = OpenableURL.parse(url) else { return }
        onMain { [opener] in opener.open(url) }
    }
}

public final class NotifierPort: Notifier, Sendable {
    private let center: any NoticePosting

    public init(center: any NoticePosting) {
        self.center = center
    }

    public func notify(notice: Notice) {
        let level: NoticeLevel =
            switch notice.severity {
            case .info: .info
            case .warning: .warning
            case .error: .error
            }
        let text = NoticeText(level: level, plugin: notice.plugin, message: notice.message)
        onMain { [center] in center.post(text) }
    }
}

/// Prompts are queued and shown one at a time by `PermissionPrompts`, each once no other modal is up.
public final class PrompterPort: PermissionPrompter, Sendable {
    private let prompts: PermissionPrompts

    @MainActor
    public init(core: CoreLink, sheets: any PermissionSheets, modals: ModalQueue) {
        prompts = PermissionPrompts(sheets: sheets, modals: modals) { core.send($0) }
    }

    public func prompt(request: PermissionPrompt) {
        let asked = PermissionRequest(
            id: request.id, name: request.name, author: request.author, version: request.version,
            permissions: request.permissions, replacing: request.replaces?.version, downgrade: request.replaces?.downgrade ?? false,
            preselected: request.preselected, fingerprint: request.signer?.fingerprint,
            marketplace: request.signer?.marketplace, newlySigned: request.signer?.newlySigned ?? false,
            paid: request.replaces?.paid ?? false)
        onMain { [prompts] in prompts.ask(asked) }
    }

    public func dismiss(requestId: UInt64) {
        onMain { [prompts] in prompts.dismiss(requestId) }
    }
}

/// Settings are read on the core's thread and applied on the main actor by `HostSettingsApplier`.
/// Settings that don't parse are logged and dropped.
public final class SettingsPort: SettingsObserver, Sendable {
    private let applier: HostSettingsApplier
    private let log: any LogPort

    public init(log: any LogPort, applier: HostSettingsApplier) {
        self.applier = applier
        self.log = log
    }

    public func settingsChanged(settings: String) {
        guard let parsed = HostSettings(json: settings) else {
            // not localized: a log line
            return log.log(level: .error, plugin: nil, message: "settings that don't parse dropped: \(settings)")
        }
        onMain { [applier] in applier.apply(parsed) }
    }
}

/// The installed plugins, for the menu bar's toggles and Settings → Plugins, shown on the main
/// actor by `PluginsSettingsModel`, and the in-app store, by `StoreSettingsModel` when the app has
/// one (notcho, not a standalone app). A list or store that doesn't parse is logged and dropped.
public final class PluginsPort: PluginsObserver, Sendable {
    private let model: PluginsSettingsModel
    private let store: StoreSettingsModel?
    private let log: any LogPort

    public init(log: any LogPort, model: PluginsSettingsModel, store: StoreSettingsModel? = nil) {
        self.model = model
        self.store = store
        self.log = log
    }

    public func storeChanged(store json: String) {
        guard let store else { return }
        guard let parsed = StoreReport.parse(json: json) else {
            // not localized: a log line
            return log.log(level: .error, plugin: nil, message: "store that doesn't parse dropped: \(json)")
        }
        onMain { [store] in store.store = parsed }
    }

    public func pluginsChanged(plugins: String) {
        guard let parsed = InstalledPlugin.list(json: plugins) else {
            // not localized: a log line
            return log.log(level: .error, plugin: nil, message: "plugin list that doesn't parse dropped: \(plugins)")
        }
        onMain { [model] in model.plugins = parsed }
    }
}

/// The hosting handoff's events (spec §15.8): whether the app hosts reaches `hosting` on the main
/// actor, the host's refusals are posted as the app's own notices, and when the app is the older
/// one, why is posted and `outdated` prompts its user to update.
public final class HandoffPort: HandoffEvents, Sendable {
    private let notices: NotifierPort
    private let onHosting: @MainActor @Sendable (Bool) -> Void
    private let onOutdated: @MainActor @Sendable () -> Void

    public init(
        center: any NoticePosting, hosting: @escaping @MainActor @Sendable (Bool) -> Void,
        outdated: @escaping @MainActor @Sendable () -> Void
    ) {
        (notices, onHosting, onOutdated) = (NotifierPort(center: center), hosting, outdated)
    }

    public func hosting(hosting: Bool) {
        onMain { [onHosting] in onHosting(hosting) }
    }

    public func notice(notice: Notice) { notices.notify(notice: notice) }

    public func outdated(notice: Notice) {
        notices.notify(notice: notice)
        onMain { [onOutdated] in onOutdated() }
    }
}
