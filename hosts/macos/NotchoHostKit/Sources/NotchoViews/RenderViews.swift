import AppKit
import NotchoHostKit
import SwiftUI

// The native renderer (spec §10.4–§10.6): one view per component over NotchoHostKit's view model,
// whose `StackPlan` and `Layout` decide the layout. Raw SwiftUI calls only, in their own module so
// the snapshot tests draw them (spec §17); controls' input, focus and VoiceOver by manual QA.

/// The slots' trees inside the notch's shape, panel-local (spec §9.1): the compact slots in the
/// boxes `CompactSlots` places beside the notch, each clipped to its box and keeping its outer edge,
/// and the expanded slot filling the panel, inset 16 × 24 pt, its tree at the top start, as the
/// simulator places them. The
/// expanded slot fades and scales in from the notch when it shows another owner (`PanelContent.
/// expandedTransitions`), only fading under Reduce Motion. Rows inside follow the user's language
/// direction (spec §10.6). VoiceOver reads the compact slots as one element and the expanded slot
/// element by element; Tab and Shift-Tab move focus between its controls in tree order (spec §19).
public struct SlotsView: View {
    let content: PanelContent
    let look: NotchLook
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.contentDirection) private var contentDirection
    @FocusState private var focus: [RenderNode.Identity]?

    public init(content: PanelContent, look: NotchLook) {
        (self.content, self.look) = (content, look)
    }

    public var body: some View {
        let slots = look.compactSlots
        // shortcut: the summary is read as last drawn, so a ticking `DateText` in it can be a tick
        // behind; redraw it on its ticks if VoiceOver users notice.
        let summary = RenderNode.compactSummary(content.compactLeading, content.compactTrailing, .system, now: Date())
        ZStack(alignment: .topLeading) {
            ZStack(alignment: .topLeading) {
                compact(content.compactLeading, .compactLeading, in: slots.leading, alignment: .leading)
                compact(content.compactTrailing, .compactTrailing, in: slots.trailing, alignment: .trailing)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(summary ?? "")
            .accessibilityHidden(summary == nil)
            if let expanded = content.expanded {
                slot(expanded, .expanded)
                    .environment(\.focus, $focus)
                    .onKeyPress(keys: [.tab, KeyEquivalent("\u{19}")]) { press in
                        focus = expanded.nextFocus(after: focus, backward: press.modifiers.contains(.shift))
                        return .handled
                    }
                    .padding(.vertical, 16)
                    .padding(.horizontal, 24)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    // At the top start: the right in a right-to-left language, as the simulator's slot.
                    .environment(\.layoutDirection, contentDirection)
                    .id(content.owners[.expanded])
                    .transition(reduceMotion ? .opacity : .opacity.combined(with: .scale(scale: 0.9, anchor: .top)))
            }
            if let dots = content.pageDots {
                PageDotsView(dots: dots)
                    .padding(.bottom, 5)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
            }
        }
        // The compact slots sit left and right of the notch whatever the language.
        .environment(\.layoutDirection, .leftToRight)
        // The panel is key only once clicked, but the open notch is the user's focus: draw controls
        // active, not in the inactive grey.
        .environment(\.controlActiveState, .key)
        .frame(width: look.shape.frame.width, height: look.shape.frame.height, alignment: .topLeading)
        .offset(x: look.shape.frame.minX, y: look.shape.frame.minY)
    }

    private func compact(_ tree: RenderNode?, _ slot: Slot, in box: CGRect, alignment: Alignment) -> some View {
        self.slot(tree, slot)
            .frame(width: box.width, height: box.height, alignment: alignment)
            .clipped()
            .offset(x: box.minX, y: box.minY)
    }

    @ViewBuilder private func slot(_ tree: RenderNode?, _ slot: Slot) -> some View {
        if let tree {
            NodeView(node: tree)
                .environment(\.revision, content.revisions[slot] ?? 0)
                .environment(\.plugin, content.owners[slot]?.plugin)
                // A plugin's new run draws its slot afresh: controls drop the old run's state.
                .id(content.owners[slot])
                .environment(\.layoutDirection, contentDirection)
        }
    }
}

/// The page dots (spec §9.2): 6 pt dots 6 pt apart, centred 5 pt above the panel's bottom edge, as
/// the simulator draws them; the visible page's opaque, the others faint. A click names its page.
struct PageDotsView: View {
    let dots: PageDots
    @Environment(\.controls) private var controls

    var body: some View {
        HStack(spacing: 6) {
            ForEach(dots.pages.indices, id: \.self) { index in
                Button {
                    controls.events.send(dots.select(index))
                } label: {
                    Circle().fill(.primary).opacity(index == dots.current ? 1 : 0.35).frame(width: 6, height: 6)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(dots.label(index))
                .accessibilityAddTraits(index == dots.current ? .isSelected : [])
            }
        }
    }
}

/// What a panel's controls reach: the core for their events, and the keyboard for a text field's
/// focus (spec §15.2).
public struct PanelControls {
    public var events: ControlEvents
    public var textFieldFocused: @MainActor (Bool) -> Void

    public init(events: ControlEvents, textFieldFocused: @escaping @MainActor (Bool) -> Void) {
        (self.events, self.textFieldFocused) = (events, textFieldFocused)
    }
}

extension EnvironmentValues {
    /// The revision of the render frame the tree being drawn came from (spec §10.3).
    @Entry public var revision: UInt64 = 0
    /// The plugin whose tree is being drawn, and where its images are (spec §10.5).
    @Entry public var plugin: String?
    @Entry public var images: ImageStore?
    /// The node being drawn, as the identities from its slot's root down (`RenderNode.focusOrder`);
    /// nil above the root.
    @Entry public var nodePath: [RenderNode.Identity]?
    /// The expanded slot's focused control.
    @Entry public var focus: FocusState<[RenderNode.Identity]?>.Binding?
    @Entry public var controls = PanelControls(events: ControlEvents(send: { _ in }, after: { _, _ in }), textFieldFocused: { _ in })
    /// The locale and time zone `Text` formats and `DateText` reads in: the system's, fixed in tests.
    @Entry public var textFormatter: TextFormatter = .system
    /// The time every `DateText` draws in place of the wall clock's, in tests; nil in the app.
    @Entry public var fixedNow: Date?
    /// The direction the slots' trees run in: the user's first preferred language's (spec §10.6),
    /// fixed in tests.
    @Entry public var contentDirection: LayoutDirection =
        rightToLeft(language: Locale.preferredLanguages.first) ? .rightToLeft : .leftToRight
}

/// One node and its subtree. In a stack it fills the width or height its plan gives it, so its
/// padding box, and the background drawn over it, fills too, as a CSS flex item's does (spec §10.6).
public struct NodeView: View {
    let node: RenderNode
    let fillsWidth: Bool
    let fillsHeight: Bool
    @Environment(\.nodePath) private var parent

    public init(node: RenderNode, fillsWidth: Bool = false, fillsHeight: Bool = false) {
        (self.node, self.fillsWidth, self.fillsHeight) = (node, fillsWidth, fillsHeight)
    }

    public var body: some View {
        let alignment = Alignment(node.placement)
        WidthBounded(bounds: node.layout.widthBounds, alignment: alignment) {
            content
                .environment(\.nodePath, parent.map { $0 + [node.id] } ?? [])
                .frame(width: node.layout.clampedWidth, height: node.layout.height, alignment: alignment)
                .frame(maxWidth: fillsWidth ? .infinity : nil, maxHeight: fillsHeight ? .infinity : nil, alignment: alignment)
        }
        // CSS's content box: the padding is outside `width` and `height`.
        .padding(node.layout.padding ?? 0)
        .modifier(Boxed(style: node.style))
        .modifier(Animated(animation: node.animation))
        .modifier(Described(description: node.accessibilityDescription, control: node.isControl))
        .accessibilityHidden(node.accessibilityHidden)
    }

    @ViewBuilder private var content: some View {
        switch node.component {
        case .stack(let stack): StackView(stack: stack, children: node.children)
        case .overlay:
            ZStack(alignment: Alignment(node.placement)) {
                ForEach(node.children) { NodeView(node: $0) }
            }
        case .spacer(let spacer): Spacer(minLength: spacer.minLength)
        case .divider: Divider()
        case .icon(let icon):
            SwiftUI.Image(systemName: icon.symbol)
                .font(.system(size: icon.size))
                .foregroundStyle(icon.color.map(Color.init) ?? .primary)
        case .image(let image): ImageView(image: image, sized: node.layout.isSized)
        case .button(let button): ButtonView(button: button, node: node)
        case .toggle(let toggle): ToggleView(toggle: toggle, node: node)
        case .slider(let slider): SliderView(slider: slider, node: node)
        case .textField(let field): TextFieldView(field: field, node: node)
        case .text(let text): TextView(text: text)
        case .dateText(let text): DateTextView(text: text)
        case .progressBar(let bar): ProgressBarView(bar: bar)
        case .progressRing(let ring): ProgressRingView(ring: ring)
        case .list: ListView(rows: node.children)
        case .pressable: PressableView(node: node)
        case .sparkline(let sparkline): SparklineView(sparkline: sparkline, node: node)
        case .menu(let menu): MenuView(menu: menu, node: node)
        // Drawn by its `Menu`, in its popup.
        case .menuItem: EmptyView()
        }
    }
}

/// `minWidth` and `maxWidth` (`WidthBounds`): SwiftUI's flexible frame offers its content its own
/// measured width when drawing it, which a stack shares out unevenly, so this one draws the content
/// with the offer it measured it with.
private struct WidthBounded: SwiftUI.Layout {
    let bounds: WidthBounds
    let alignment: Alignment

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let content = subviews[0].sizeThatFits(offer(proposal))
        return CGSize(width: bounds.width(content: content.width, offered: proposal.width), height: content.height)
    }

    func placeSubviews(in box: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let anchor = UnitPoint(x: alignment.horizontal.fraction, y: alignment.vertical.fraction)
        subviews[0].place(
            at: CGPoint(x: box.minX + box.width * anchor.x, y: box.minY + box.height * anchor.y), anchor: anchor,
            proposal: offer(proposal))
    }

    private func offer(_ proposal: ProposedViewSize) -> ProposedViewSize {
        ProposedViewSize(width: bounds.offer(proposal.width), height: proposal.height)
    }
}

/// The box style (spec §10.5) around a node's padding box, as the simulator's CSS draws it: the
/// background, the children clipped to rounded corners (a radius above half the side draws a
/// capsule, as `RoundedRectangle` clamps it), the border inside the box, then the opacity.
private struct Boxed: ViewModifier {
    let style: BoxStyle

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: style.radius)
        content
            .background(style.background.map(Color.init) ?? .clear, in: shape)
            .clipped(to: style.clips ? shape : nil)
            .overlay {
                if let border = style.border { shape.strokeBorder(Color(border.color), lineWidth: border.width) }
            }
            .opacity(style.opacity)
    }
}

/// The `animation` hint over the node's box (`AnimationHint`): a pulse fades it, a shimmer masks it
/// with a dimmer band sweeping left to right in every language, as the simulator's stylesheet does.
/// It ticks only while drawn (the expanded slot's view leaves when the panel collapses, and a
/// suspended plugin's trees go), starting again from its start; under Reduce Motion it is still, and
/// snapshots (`fixedNow`) draw it at its start.
private struct Animated: ViewModifier {
    let animation: AnimationHint
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.fixedNow) private var fixedNow
    @State private var start = Date()

    func body(content: Content) -> some View {
        if animation == .none || reduceMotion {
            content
        } else {
            TimelineView(.animation(paused: fixedNow != nil)) { context in
                let elapsed = fixedNow == nil ? context.date.timeIntervalSince(start) : 0
                if animation == .shimmer {
                    content.mask { ShimmerMask(offset: animation.maskOffset(elapsed: elapsed)) }
                } else {
                    content.opacity(animation.opacity(elapsed: elapsed))
                }
            }
            .onAppear { start = Date() }
        }
    }
}

/// A shimmer's mask: three box widths of opaque, its middle fading to 40 %, `offset` box widths from
/// the box's left edge.
private struct ShimmerMask: View {
    let offset: Double

    var body: some View {
        GeometryReader { box in
            LinearGradient(
                stops: [
                    .init(color: .black, location: 0.4), .init(color: .black.opacity(0.4), location: 0.5),
                    .init(color: .black, location: 0.6),
                ],
                startPoint: .leading, endPoint: .trailing
            )
            .frame(width: box.size.width * 3)
            .offset(x: box.size.width * offset)
        }
        .environment(\.layoutDirection, .leftToRight)
    }
}

extension View {
    /// `self` clipped to `shape`; unclipped when `nil`.
    @ViewBuilder fileprivate func clipped(to shape: RoundedRectangle?) -> some View {
        if let shape { clipShape(shape) } else { self }
    }
}

/// A `Stack` laid out by its plan: `FlexLayout` measures the children and places them where
/// `StackPlan.lengths` puts them.
private struct StackView: View {
    let stack: Component.Stack
    let children: [RenderNode]

    var body: some View {
        let plan = StackPlan(stack, children: children)
        if stack.direction == .row {
            RowLayout(plan: plan) { items(plan) }
        } else {
            ColumnLayout(plan: plan) { items(plan) }
        }
    }

    private func items(_ plan: StackPlan) -> some View {
        ForEach(plan.entries) { entry in
            NodeView(node: children[entry.index], fillsWidth: entry.fillsWidth, fillsHeight: entry.fillsHeight)
        }
    }
}

/// A stack's layout, as the simulator's flex box (spec §10.6): each child is measured at its own
/// size and its smallest along the stack, `StackPlan.lengths` gives each its length, and the
/// children are placed in order with the gaps between them, across the stack by the plan's `cross`.
/// SwiftUI mirrors a row for right-to-left.
private protocol FlexLayout: SwiftUI.Layout where Cache == () {
    var plan: StackPlan { get }
    static var row: Bool { get }
}

private struct RowLayout: FlexLayout {
    let plan: StackPlan
    static let row = true
    static var layoutProperties: LayoutProperties { .stack(.horizontal) }
}

private struct ColumnLayout: FlexLayout {
    let plan: StackPlan
    static let row = false
    static var layoutProperties: LayoutProperties { .stack(.vertical) }
}

extension LayoutProperties {
    /// A stack's properties: a `Spacer` or `Divider` in it runs along `axis`.
    fileprivate static func stack(_ axis: Axis) -> Self {
        var properties = LayoutProperties()
        properties.stackOrientation = axis
        return properties
    }
}

extension FlexLayout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let lengths = self.lengths(proposal, subviews)
        let cross = zip(subviews, lengths.children).map { across($0.sizeThatFits(offer($1, proposal))) }.max() ?? 0
        return size(along: (lengths.children + lengths.gaps).reduce(0, +), across: cross)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let lengths = self.lengths(proposal, subviews)
        let fraction: CGFloat = plan.cross == .start ? 0 : plan.cross == .end ? 1 : 0.5
        var position: CGFloat = 0
        for (index, subview) in subviews.enumerated() {
            position += lengths.gaps[index]
            let offer = offer(lengths.children[index], proposal)
            let spare = across(bounds.size) - across(subview.sizeThatFits(offer))
            let offset = size(along: position, across: spare * fraction)
            subview.place(at: CGPoint(x: bounds.minX + offset.width, y: bounds.minY + offset.height), proposal: offer)
            position += lengths.children[index]
        }
    }

    /// The plan's lengths for these children in this proposal. A child's own size is its ideal one,
    /// CSS's max-content; one that doesn't grow takes what it takes of the whole stack when that is
    /// more: SwiftUI's text fields, sliders and progress bars have no width of their own, so they
    /// fill (docs/parity.md).
    private func lengths(_ proposal: ProposedViewSize, _ subviews: Subviews) -> (children: [CGFloat], gaps: [CGFloat]) {
        let available = Self.row ? proposal.width : proposal.height
        let bases = zip(subviews, plan.entries).map { subview, entry in
            let ideal = along(subview.sizeThatFits(offer(nil, proposal)))
            return entry.grow > 0 ? ideal : max(ideal, along(subview.sizeThatFits(offer(available, proposal))))
        }
        return plan.lengths(bases: bases, minimums: subviews.map { along($0.sizeThatFits(offer(0, proposal))) }, available: available)
    }

    /// A child's offer: `length` along the stack, the stack's own offer across it.
    private func offer(_ length: CGFloat?, _ proposal: ProposedViewSize) -> ProposedViewSize {
        Self.row ? ProposedViewSize(width: length, height: proposal.height) : ProposedViewSize(width: proposal.width, height: length)
    }

    private func along(_ size: CGSize) -> CGFloat { Self.row ? size.width : size.height }
    private func across(_ size: CGSize) -> CGFloat { Self.row ? size.height : size.width }
    private func size(along: CGFloat, across: CGFloat) -> CGSize {
        Self.row ? CGSize(width: along, height: across) : CGSize(width: across, height: along)
    }
}

/// An `Image` (spec §10.5): the pixels the core decoded for its plugin and `src`, fitted into its box
/// (`contain` letterboxes, `cover` crops), the box's corners rounded by `radius`, as the simulator's
/// `object-fit` does. Until they arrive, or when they never do (refused, failed, too large), its box
/// is a placeholder. Unsized, it takes its pixels' size, and has none before they arrive, as an
/// `<img>` does.
private struct ImageView: View {
    let image: Component.Image
    let sized: Bool
    @Environment(\.plugin) private var plugin
    @Environment(\.images) private var images

    var body: some View {
        let box = RoundedRectangle(cornerRadius: image.radius)
        let pixels = plugin.flatMap { images?.image(plugin: $0, src: image.src) }
        if let pixels, !sized {
            SwiftUI.Image(decorative: pixels, scale: 1).fixedSize().clipShape(box)
        } else if let pixels {
            SwiftUI.Image(decorative: pixels, scale: 1)
                .resizable()
                .aspectRatio(contentMode: image.fit == .cover ? .fill : .fit)
                .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
                .clipShape(box)
        } else if sized {
            box.fill(.quaternary)
        }
    }
}

/// A `Button` (spec §10.5): its icon, its label or both, styled by its variant; `onPress` with no
/// value.
private struct ButtonView: View {
    let button: Component.Button
    let node: RenderNode
    @Environment(\.revision) private var revision
    @Environment(\.controls) private var controls

    var body: some View {
        let base = SwiftUI.Button(role: button.variant == .destructive ? .destructive : nil) {
            guard let handler = node.handlers["onPress"] else { return }
            controls.events.send(HostEvents.uiEvent(revision: revision, handler: handler, value: .none))
        } label: {
            IconLabel(label: button.label, symbol: button.symbol)
        }
        .modifier(Labelled(node: node))
        // The tint fills a primary button; the other variants draw no fill, so it colours their label.
        .tint(button.color.map(Color.init))
        .labelColor(button.variant == .primary ? nil : button.color.map(Color.init))
        switch button.variant {
        case .primary: base.buttonStyle(.borderedProminent)
        case .secondary, .destructive: base.buttonStyle(.bordered)
        case .plain: base.buttonStyle(.plain)
        }
    }
}

/// A button's or menu's look: its icon, its label or both.
private struct IconLabel: View {
    let label: String?
    let symbol: String?

    var body: some View {
        switch (symbol, label) {
        case (let symbol?, let label?): Label(label, systemImage: symbol)
        case (let symbol?, nil): SwiftUI.Image(systemName: symbol)
        case (nil, let label): SwiftUI.Text(label ?? "")
        }
    }
}

/// A `Menu` (spec §10.5): a secondary button that opens an `NSMenu` of its items, which keeps itself
/// on screen over the notch's edge and takes the arrow keys, Return, Escape and VoiceOver. An item
/// sends `onSelect` from the tree it was drawn in, so one the plugin removed while the menu was open
/// reaches a handler the SDK still holds or is ignored (§10.3). Dimmed while no item can be chosen.
private struct MenuView: View {
    let menu: Component.Menu
    let node: RenderNode
    @Environment(\.revision) private var revision
    @Environment(\.controls) private var controls

    var body: some View {
        SwiftUI.Menu {
            ForEach(node.children) { item in
                if case .menuItem(let entry) = item.component {
                    SwiftUI.Button(role: entry.destructive ? .destructive : nil) {
                        if let event = item.press(revision: revision) { controls.events.send(event) }
                    } label: {
                        IconLabel(label: entry.label, symbol: entry.symbol)
                    }
                    .environment(\.isEnabled, item.isEnabled)
                }
            }
        } label: {
            IconLabel(label: menu.label, symbol: menu.symbol)
        }
        .menuStyle(.button)
        .buttonStyle(.bordered)
        .menuIndicator(.hidden)
        .fixedSize()
        .modifier(Labelled(node: node))
    }
}

/// A `Pressable` (spec §10.5): its children as a button's label, laid out as a default `Stack`, highlighted while hovered or
/// pressed. The innermost control takes a click (SwiftUI hit-tests the deepest button), and Space
/// or Return press it only while it has the focus itself, not a control inside.
private struct PressableView: View {
    let node: RenderNode
    @Environment(\.revision) private var revision
    @Environment(\.controls) private var controls
    @Environment(\.nodePath) private var path
    @Environment(\.focus) private var focus

    var body: some View {
        SwiftUI.Button(action: press) {
            // Its children are laid out as in a `Stack` with the defaults: a column, at the start.
            StackView(stack: Component.Stack(), children: node.children)
        }
        .buttonStyle(Highlighted())
        .modifier(Labelled(node: node))
        .onKeyPress(keys: [.space, .return]) { _ in
            guard focus?.wrappedValue == path else { return .ignored }
            press()
            return .handled
        }
    }

    private func press() {
        if let event = node.press(revision: revision) { controls.events.send(event) }
    }
}

/// `Component.Pressable.highlight` over the whole box, so a press anywhere in it counts.
private struct Highlighted: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { HighlightedLabel(configuration: configuration) }
}

private struct HighlightedLabel: View {
    let configuration: ButtonStyleConfiguration
    @State private var hovered = false
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        configuration.label
            .contentShape(Rectangle())
            .opacity(Component.Pressable.highlight(hovered: hovered, pressed: configuration.isPressed, enabled: enabled))
            .onHover { hovered = $0 }
    }
}

extension View {
    /// `color` for the label's text and symbols; the style's own when `nil`.
    @ViewBuilder fileprivate func labelColor(_ color: Color?) -> some View {
        if let color { foregroundStyle(color) } else { self }
    }
}

/// The plugin's value as drawn in one tree: a change of any part draws it again (spec §10.5).
private struct Drawn<Value: Equatable>: Equatable {
    let value: Value
    let revision: UInt64
    let handlers: [String: String]
}

/// A `Toggle`: flips at once, then reconciles with the plugin's next render (`ControlInput`).
private struct ToggleView: View {
    let toggle: Component.Toggle
    let node: RenderNode
    @Environment(\.revision) private var revision
    @Environment(\.controls) private var controls
    @State private var input: ControlInput<Bool>

    init(toggle: Component.Toggle, node: RenderNode) {
        (self.toggle, self.node) = (toggle, node)
        _input = State(initialValue: ControlInput(toggle.value, revision: 0, handlers: node.handlers))
    }

    var body: some View {
        SwiftUI.Toggle(toggle.label, isOn: Binding(get: { input.value }, set: { input.change($0, controls.events) }))
            .toggleStyle(.switch)
            .modifier(Labelled(node: node))
            .onChange(of: Drawn(value: toggle.value, revision: revision, handlers: node.handlers), initial: true) {
                input.drawn($1.value, revision: $1.revision, handlers: $1.handlers)
            }
    }
}

/// A `Slider`: held while dragged, `onChange` throttled, `onCommit` at the end (`ControlInput`).
private struct SliderView: View {
    let slider: Component.Slider
    let node: RenderNode
    @Environment(\.revision) private var revision
    @Environment(\.controls) private var controls
    @State private var input: ControlInput<Double>

    init(slider: Component.Slider, node: RenderNode) {
        (self.slider, self.node) = (slider, node)
        _input = State(initialValue: ControlInput(slider.value, revision: 0, handlers: node.handlers))
    }

    var body: some View {
        let value = Binding(get: { input.value }, set: { input.slide($0, controls.events) })
        let editing = { (editing: Bool) in input.editing(editing, controls.events) }
        Group {
            if let step = slider.step {
                SwiftUI.Slider(value: value, in: slider.min...slider.max, step: step, onEditingChanged: editing)
            } else {
                SwiftUI.Slider(value: value, in: slider.min...slider.max, onEditingChanged: editing)
            }
        }
        .tint(slider.color.map(Color.init))
        .modifier(Labelled(node: node))
        .onChange(of: Drawn(value: slider.value, revision: revision, handlers: node.handlers), initial: true) {
            input.drawn($1.value, revision: $1.revision, handlers: $1.handlers)
        }
    }
}

/// A `TextField`: an AppKit field, which tells an IME composition (marked text) from typing.
private struct TextFieldView: View {
    let field: Component.TextField
    let node: RenderNode
    @Environment(\.revision) private var revision
    @Environment(\.controls) private var controls
    @State private var input: ControlInput<String>

    init(field: Component.TextField, node: RenderNode) {
        (self.field, self.node) = (field, node)
        _input = State(initialValue: ControlInput(field.value, revision: 0, handlers: node.handlers))
    }

    var body: some View {
        EditableText(text: input.value, placeholder: field.placeholder, input: input, controls: controls)
            .modifier(Labelled(node: node, focusable: false))
            .onChange(of: Drawn(value: field.value, revision: revision, handlers: node.handlers), initial: true) {
                input.drawn($1.value, revision: $1.revision, handlers: $1.handlers)
            }
    }
}

private struct EditableText: NSViewRepresentable {
    let text: String
    let placeholder: String?
    let input: ControlInput<String>
    let controls: PanelControls

    func makeNSView(context: Context) -> FocusingField {
        let view = FocusingField()
        view.delegate = context.coordinator
        view.focused = { context.coordinator.controls.textFieldFocused(true) }
        return view
    }

    func updateNSView(_ view: FocusingField, context: Context) {
        context.coordinator.controls = controls
        view.placeholderString = placeholder
        view.isEnabled = context.environment.isEnabled
        // Never under a composition: replacing the text would cancel it.
        let composing = (view.currentEditor() as? NSTextView)?.hasMarkedText() ?? false
        // The plugin's new value puts the caret at its end; its same value keeps it.
        if view.stringValue != text, !composing {
            view.stringValue = text
            view.currentEditor()?.selectedRange = NSRange(location: (text as NSString).length, length: 0)
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(input: input, controls: controls) }

    final class Coordinator: NSObject, NSTextFieldDelegate {
        let input: ControlInput<String>
        var controls: PanelControls

        init(input: ControlInput<String>, controls: PanelControls) {
            (self.input, self.controls) = (input, controls)
        }

        func controlTextDidChange(_ note: Notification) {
            guard let field = note.object as? NSTextField else { return }
            if (field.currentEditor() as? NSTextView)?.hasMarkedText() == true {
                input.compose(field.stringValue)
            } else {
                input.change(field.stringValue, controls.events)
            }
        }

        func controlTextDidEndEditing(_ note: Notification) {
            controls.textFieldFocused(false)
        }

        /// Return outside a composition submits; during one it commits the composition instead.
        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            guard selector == #selector(NSResponder.insertNewline(_:)) else { return false }
            input.submit(controls.events)
            return true
        }
    }
}

/// A text field that says when it takes focus: the panel then holds the keyboard (spec §15.2).
final class FocusingField: NSTextField {
    var focused: () -> Void = {}

    override func becomeFirstResponder() -> Bool {
        let took = super.becomeFirstResponder()
        if took { focused() }
        return took
    }
}

/// A control's accessibility label (`RenderNode.spokenText`), whether it takes input, and its place
/// in the expanded slot's Tab order. (Not `.disabled`, which the gates' skipped-test lint reads as a
/// test trait.) A text field takes focus on its own: `focusable` makes the others.
private struct Labelled: ViewModifier {
    let node: RenderNode
    var focusable = true
    @Environment(\.nodePath) private var path
    @Environment(\.focus) private var focus

    func body(content: Content) -> some View {
        let label = content.environment(\.isEnabled, node.isEnabled).spoken(node.spokenText(.system, now: Date()))
        if let focus, let path, node.focusOrder.first == [] {
            if focusable {
                label.focusable().focused(focus, equals: path)
            } else {
                label.focused(focus, equals: path)
            }
        } else {
            label
        }
    }
}

/// The node's role, state and value as VoiceOver hears them (`RenderNode.accessibilityDescription`).
/// A node that isn't a control becomes one element, read as what it holds; dimming it turns
/// `isEnabled` off, which a control inside sets again for itself (`Labelled`), so it keeps its input.
private struct Described: ViewModifier {
    let description: AccessibilityDescription?
    let control: Bool

    func body(content: Content) -> some View {
        if let description, control {
            content.accessibilityAddTraits(description.traits).valued(description.value)
        } else if let description {
            content
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(description.traits)
                .valued(description.value)
                .transformEnvironment(\.isEnabled) { $0 = $0 && !description.dimmed }
        } else {
            content
        }
    }
}

extension AccessibilityDescription {
    /// The role's VoiceOver trait, and `isSelected`. SwiftUI has no trait for `adjustable` or
    /// `alert`: those read as what they hold.
    var traits: AccessibilityTraits {
        let role: AccessibilityTraits =
            switch self.role {
            case .button, .radio, .tab: .isButton
            case .checkbox: .isToggle
            case .link: .isLink
            case .header: .isHeader
            case .image: .isImage
            case .progressbar: .updatesFrequently
            case .adjustable, .alert, nil: []
            }
        return selected ? role.union(.isSelected) : role
    }
}

extension View {
    /// Read as `text` when there is one; else as the control reads itself.
    @ViewBuilder fileprivate func spoken(_ text: String?) -> some View {
        if let text { accessibilityLabel(SwiftUI.Text(text)) } else { self }
    }

    /// Its value read as `text` when there is one; else as it reads its own.
    @ViewBuilder fileprivate func valued(_ text: String?) -> some View {
        if let text { accessibilityValue(SwiftUI.Text(text)) } else { self }
    }
}

extension StackPlan.Cross {
    fileprivate var vertical: VerticalAlignment {
        switch self {
        case .start: .top
        case .center: .center
        case .end: .bottom
        }
    }

    fileprivate var horizontal: HorizontalAlignment {
        switch self {
        case .start: .leading
        case .center: .center
        case .end: .trailing
        }
    }
}

extension HorizontalAlignment {
    /// Leading's share of the spare width: 0 at the leading edge.
    fileprivate var fraction: CGFloat { self == .leading ? 0 : self == .trailing ? 1 : 0.5 }
}

extension VerticalAlignment {
    fileprivate var fraction: CGFloat { self == .top ? 0 : self == .bottom ? 1 : 0.5 }
}

extension Alignment {
    /// Start is leading, so it follows the layout direction.
    fileprivate init(_ placement: Placement) {
        self.init(horizontal: placement.horizontal.horizontal, vertical: placement.vertical.vertical)
    }
}

extension Color {
    /// A protocol colour: hex as is, a semantic name as the system colour; an unknown name black.
    public init(_ colour: NotchColor) {
        switch colour {
        case .rgba(let red, let green, let blue, let alpha): self.init(.sRGB, red: red, green: green, blue: blue, opacity: alpha)
        case .named(let name): self = Self.named[name] ?? .black
        }
    }

    private static let named: [String: Color] = [
        "primary": .primary, "secondary": .secondary, "tertiary": Color(nsColor: .tertiaryLabelColor), "accent": .accentColor,
        "red": .red, "orange": .orange, "yellow": .yellow, "green": .green, "mint": .mint, "teal": .teal, "cyan": .cyan,
        "blue": .blue, "indigo": .indigo, "purple": .purple, "pink": .pink, "brown": .brown, "gray": .gray, "white": .white,
        "black": .black,
    ]
}
