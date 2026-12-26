import CoreGraphics
import Foundation

/// The panels the notches are drawn in, one per display (spec §15.2): an AppKit adapter.
@MainActor
public protocol PanelHosting: AnyObject {
    /// Shows `display`'s panel at `frame`, in AppKit's global space, drawing `look` in it, its
    /// shape panel-local from the top-left corner.
    func show(display: String, frame: CGRect, look: NotchLook)
    func hide(display: String)
    /// Draws `content` in `display`'s notch.
    func fill(display: String, content: PanelContent)
    /// Tells VoiceOver `text` (spec §19); nothing when VoiceOver is off.
    func announce(_ text: String)
}

/// The trees a notch draws (spec §9.5), each slot's `nil` when it shows none.
public struct PanelContent: Sendable, Equatable {
    public var compactLeading: RenderNode?
    public var compactTrailing: RenderNode?
    public var expanded: RenderNode?
    /// The latest revision of the plugin each tree is of, which its controls' events carry
    /// (spec §10.3).
    public var revisions: [Slot: UInt64]
    /// Whose tree each slot draws, for the slots that have one: its images are the plugin's
    /// (spec §10.5), and a new run draws the slot afresh.
    public var owners: [Slot: SlotOwner]
    /// The page dots under the open panel; `nil` for none (spec §9.2).
    public var pageDots: PageDots?

    public init(
        compactLeading: RenderNode? = nil, compactTrailing: RenderNode? = nil, expanded: RenderNode? = nil, revisions: [Slot: UInt64] = [:],
        owners: [Slot: SlotOwner] = [:], pageDots: PageDots? = nil
    ) {
        (self.compactLeading, self.compactTrailing, self.expanded) = (compactLeading, compactTrailing, expanded)
        (self.revisions, self.owners, self.pageDots) = (revisions, owners, pageDots)
    }
}

/// The plugin a slot's tree is of, and which of its runs (each load counts one) drew it.
public struct SlotOwner: Sendable, Hashable {
    public let plugin: String
    public let run: Int

    public init(plugin: String, run: Int) {
        (self.plugin, self.run) = (plugin, run)
    }
}

/// Places a panel on each display the core sends state frames for (ADR 0002): a strip across the
/// top of the display, as tall as the largest expanded panel and its shadow, so the shape moves
/// inside it and the panel itself never moves. Its top-left corner is the display's, so the shape
/// is drawn display-local. Every screen-parameter change places each panel again.
@MainActor
public final class NotchPanels {
    /// The largest expanded panel (360 pt, spec §9.1) and the largest shadow under it (64 pt).
    static let height: CGFloat = 424

    private let screens: @MainActor () -> [Screen]
    private let host: any PanelHosting
    private let shapeChanged: @MainActor (String, NotchShape?) -> Void
    private var frames: [String: StateFrame] = [:]
    private let icons: IconMap
    private let images: ImageStore
    /// Each plugin's latest tree per slot, its render frames folded (spec §10.1).
    private var trees: [String: [Slot: RenderNode]] = [:]
    /// Each plugin's latest revision; one not above it starts a new run.
    private var revisions: [String: UInt64] = [:]
    /// How many runs each plugin started after its first.
    private var runs: [String: Int] = [:]
    private var drawn: [String: PanelContent] = [:]
    /// The plugin whose alert shows, and whether it was announced.
    private var alert: (plugin: String, announced: Bool)?
    /// Off while the app is another app's guest (spec §15.8): it draws no notch.
    public var drawing = true {
        didSet { screensChanged() }
    }

    /// `shapeChanged` gets each display's shape as it is drawn, `nil` once hidden, for `Mouse`;
    /// `icons` maps the trees' icon names; `images` hears which images each render frame shows.
    public init(
        screens: @escaping @MainActor () -> [Screen], host: any PanelHosting, icons: IconMap, images: ImageStore,
        shapeChanged: @escaping @MainActor (String, NotchShape?) -> Void
    ) {
        self.screens = screens
        self.host = host
        self.icons = icons
        self.images = images
        self.shapeChanged = shapeChanged
    }

    /// Takes the `FrameSequencer`'s frames: state frames move their display's panel and say whose
    /// trees it shows, render frames change a plugin's trees. A frame that can't be read is dropped.
    public func present(_ frame: Frame) {
        switch frame.stream {
        case .state:
            guard let state = StateFrame(json: frame.json) else { return }
            frames[state.display] = state
            place(state, on: screens())
            fill(state)
            announceAlert()
        case .render:
            guard let render = RenderFrame(json: frame.json, icons: icons) else { return }
            if let last = revisions[render.plugin], render.revision <= last {
                // A reload or restart counts revisions again: the old run's trees go. Its images
                // stay: the core forgets them on unload, and the new run's may already be here.
                trees[render.plugin] = nil
                runs[render.plugin, default: 0] += 1
            }
            revisions[render.plugin] = render.revision
            for (slot, tree) in render.slots {
                trees[render.plugin, default: [:]][slot] = tree
                images.shown(plugin: render.plugin, srcs: tree?.imageSources ?? [])
            }
            for display in frames.keys.sorted() { fill(frames[display]!) }
            announceAlert()
        }
    }

    /// Announces an alert once, with what its page reads (spec §9.4 item 7, §19), as soon as the
    /// page has drawn something to read: it mounts as the alert opens (§9.5). Hovered into a user
    /// panel, it isn't announced again.
    private func announceAlert() {
        let plugin = frames.keys.sorted().lazy.compactMap { self.frames[$0] }.first(where: \.alert)?.pagePlugin
        if plugin != alert?.plugin { alert = plugin.map { ($0, false) } }
        guard let alert, !alert.announced,
            let text = trees[alert.plugin]?[.expanded]?.spokenText(
                TextFormatter(locale: .autoupdatingCurrent, timeZone: .autoupdatingCurrent), now: Date())
        else { return }
        self.alert?.announced = true
        host.announce(text)
    }

    /// Draws the trees `state` names, when they changed.
    private func fill(_ state: StateFrame) {
        let compact = state.compactPlugin.flatMap { trees[$0] }
        var shown: [Slot: UInt64] = [:]
        var owners: [Slot: SlotOwner] = [:]
        for (plugin, slots) in [(state.compactPlugin, [Slot.compactLeading, .compactTrailing]), (state.pagePlugin, [.expanded])] {
            guard let plugin else { continue }
            for slot in slots where trees[plugin]?[slot] != nil {
                shown[slot] = revisions[plugin]
                owners[slot] = SlotOwner(plugin: plugin, run: runs[plugin, default: 0])
            }
        }
        let content = PanelContent(
            compactLeading: compact?[.compactLeading], compactTrailing: compact?[.compactTrailing],
            expanded: state.pagePlugin.flatMap { trees[$0]?[.expanded] }, revisions: shown, owners: owners,
            pageDots: PageDots(pages: state.pages, page: state.pagePlugin))
        guard content != drawn[state.display, default: PanelContent()] else { return }
        drawn[state.display] = content
        host.fill(display: state.display, content: content)
    }

    /// Displays were added, removed, rearranged or resized. A display the core stops using gets a
    /// hidden frame from it (spec §8.3).
    public func screensChanged() {
        let screens = screens()
        for display in frames.keys.sorted() {
            place(frames[display]!, on: screens)
        }
    }

    private func place(_ state: StateFrame, on screens: [Screen]) {
        // Reported displays only: never Sidecar, nor a screen mirroring another (spec §15.3).
        guard drawing, let display = Displays.report(screens).first(where: { $0.id == state.display }),
            let screen = screens.first(where: { $0.id == state.display }),
            let look = state.look(on: display.bounds, notch: display.notch)
        else {
            host.hide(display: state.display)
            return shapeChanged(state.display, nil)
        }
        let height = min(Self.height, screen.frame.height)
        let panel = CGRect(x: screen.frame.minX, y: screen.frame.maxY - height, width: screen.frame.width, height: height)
        host.show(display: state.display, frame: panel, look: look)
        shapeChanged(state.display, look.shape)
    }
}
