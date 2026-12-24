import CoreGraphics

/// The panels the notches are drawn in, one per display (spec §15.2): an AppKit adapter.
@MainActor
public protocol PanelHosting: AnyObject {
    /// Shows `display`'s panel at `frame`, in AppKit's global space, drawing `look` in it, its
    /// shape panel-local from the top-left corner.
    func show(display: String, frame: CGRect, look: NotchLook)
    func hide(display: String)
    /// Draws `content` in `display`'s notch.
    func fill(display: String, content: PanelContent)
}

/// The trees a notch draws (spec §9.5), each slot's `nil` when it shows none.
public struct PanelContent: Sendable, Equatable {
    public var compactLeading: RenderNode?
    public var compactTrailing: RenderNode?
    public var expanded: RenderNode?
    /// The revision of the render frame each tree came from, which its controls' events carry
    /// (spec §10.3).
    public var revisions: [Slot: UInt64]
    /// The plugin each slot's tree is of, for the slots that have one, whose images its `Image`s draw (spec §10.5).
    public var plugins: [Slot: String]

    public init(
        compactLeading: RenderNode? = nil, compactTrailing: RenderNode? = nil, expanded: RenderNode? = nil, revisions: [Slot: UInt64] = [:],
        plugins: [Slot: String] = [:]
    ) {
        (self.compactLeading, self.compactTrailing, self.expanded) = (compactLeading, compactTrailing, expanded)
        (self.revisions, self.plugins) = (revisions, plugins)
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
    /// The revision of the frame each of those trees came from.
    private var revisions: [String: [Slot: UInt64]] = [:]
    private var drawn: [String: PanelContent] = [:]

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
        case .render:
            guard let render = RenderFrame(json: frame.json, icons: icons) else { return }
            for (slot, tree) in render.slots {
                trees[render.plugin, default: [:]][slot] = tree
                revisions[render.plugin, default: [:]][slot] = render.revision
                images.shown(plugin: render.plugin, srcs: tree?.imageSources ?? [])
            }
            for display in frames.keys.sorted() { fill(frames[display]!) }
        }
    }

    /// Draws the trees `state` names, when they changed.
    private func fill(_ state: StateFrame) {
        let compact = state.compactPlugin.flatMap { trees[$0] }
        var shown: [Slot: UInt64] = [:]
        var plugins: [Slot: String] = [:]
        for (plugin, slots) in [(state.compactPlugin, [Slot.compactLeading, .compactTrailing]), (state.pagePlugin, [.expanded])] {
            for slot in slots {
                shown[slot] = plugin.flatMap { revisions[$0]?[slot] }
                plugins[slot] = plugin.flatMap { trees[$0]?[slot] == nil ? nil : $0 }
            }
        }
        let content = PanelContent(
            compactLeading: compact?[.compactLeading], compactTrailing: compact?[.compactTrailing],
            expanded: state.pagePlugin.flatMap { trees[$0]?[.expanded] }, revisions: shown, plugins: plugins)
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
        guard let display = Displays.report(screens).first(where: { $0.id == state.display }),
            let screen = screens.first(where: { $0.id == state.display }),
            let look = state.look(on: display.bounds)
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
