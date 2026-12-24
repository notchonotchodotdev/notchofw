import AppKit
import NotchoHostKit
import SwiftUI

// The native renderer (spec §10.4–§10.6): one view per component over NotchoHostKit's view model,
// whose `StackPlan` and `Layout` decide the layout. Raw SwiftUI calls only; manual QA.

/// The slots' trees inside the notch's shape, panel-local (spec §9.1): the compact slots either
/// side of it, inset 12 pt, and the expanded slot filling the panel, inset 16 × 24 pt, as the
/// simulator places them. Rows inside follow the user's language direction (spec §10.6).
struct SlotsView: View {
    let content: PanelContent
    let shape: NotchShape

    var body: some View {
        ZStack {
            HStack(spacing: 0) {
                slot(content.compactLeading).padding(.leading, 12)
                Spacer(minLength: 0)
                slot(content.compactTrailing).padding(.trailing, 12)
            }
            if let expanded = content.expanded {
                slot(expanded)
                    .padding(.vertical, 16)
                    .padding(.horizontal, 24)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    .transition(.opacity.combined(with: .scale(scale: 0.9, anchor: .top)))
            }
        }
        // The compact slots sit left and right of the notch whatever the language.
        .environment(\.layoutDirection, .leftToRight)
        .frame(width: shape.frame.width, height: shape.frame.height)
        .offset(x: shape.frame.minX, y: shape.frame.minY)
    }

    @ViewBuilder private func slot(_ tree: RenderNode?) -> some View {
        if let tree {
            NodeView(node: tree)
                .environment(\.layoutDirection, rightToLeft(language: Locale.preferredLanguages.first) ? .rightToLeft : .leftToRight)
        }
    }
}

extension NSAppearance {
    /// The notch's appearance: dark, high-contrast under Increase Contrast (`PanelAppearance`).
    static var notch: NSAppearance? {
        NSAppearance(
            named: NSAppearance.Name(
                PanelAppearance(increaseContrast: NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast).rawValue))
    }
}

extension IconMap {
    /// The generated `icons.json` the app bundles; without it every icon is the placeholder.
    static let bundled =
        Bundle.main.url(forResource: "icons", withExtension: "json").flatMap { try? Data(contentsOf: $0) }.flatMap(IconMap.init(json:))
        ?? IconMap()
}

/// One node and its subtree.
struct NodeView: View {
    let node: RenderNode

    var body: some View {
        content
            .frame(width: node.layout.clampedWidth, height: node.layout.height)
            .frame(
                minWidth: node.layout.clampedWidth == nil ? node.layout.minWidth : nil,
                maxWidth: node.layout.clampedWidth == nil ? node.layout.maxWidth : nil
            )
            // CSS's content box: the padding is outside `width` and `height`.
            .padding(node.layout.padding ?? 0)
            .accessibilityHidden(node.accessibilityHidden)
    }

    @ViewBuilder private var content: some View {
        switch node.component {
        case .stack(let stack): StackView(stack: stack, children: node.children)
        case .overlay(let overlay):
            ZStack(alignment: Alignment(overlay.align)) {
                ForEach(node.children) { NodeView(node: $0) }
            }
        case .spacer(let spacer): Spacer(minLength: spacer.minLength)
        case .divider: Divider()
        case .icon(let icon):
            SwiftUI.Image(systemName: icon.symbol)
                .font(.system(size: icon.size))
                .foregroundStyle(icon.color.map(Color.init) ?? .primary)
        case .image(let image): ImageView(image: image)
        case .list:
            VStack(alignment: .leading, spacing: 0) {
                ForEach(node.children) { NodeView(node: $0) }
            }
        default: Placeholder(name: node.type)
        }
    }
}

/// A `Stack` as a SwiftUI stack with no spacing of its own: the plan's gaps space it.
private struct StackView: View {
    let stack: Component.Stack
    let children: [RenderNode]

    var body: some View {
        let plan = StackPlan(stack, children: children)
        if stack.direction == .row {
            HStack(alignment: plan.cross.vertical, spacing: 0) { items(plan) }
        } else {
            VStack(alignment: plan.cross.horizontal, spacing: 0) { items(plan) }
        }
    }

    private func items(_ plan: StackPlan) -> some View {
        let row = stack.direction == .row
        return ForEach(Array(plan.items.enumerated()), id: \.offset) { _, item in
            switch item {
            case .child(let index):
                let child = children[index]
                // shortcut: growing children share the free space equally, not by their `grow` ratio;
                // lay the stack out with a custom `Layout` if a plugin needs proportional shares.
                let grows = (child.layout.grow ?? 0) > 0
                NodeView(node: child)
                    .frame(
                        maxWidth: (row ? grows : plan.stretches) ? .infinity : nil,
                        maxHeight: (row ? plan.stretches : grows) ? .infinity : nil, alignment: .topLeading
                    )
                    .id(child.id)
            case .gap(let length, let flexible):
                if flexible {
                    Spacer(minLength: length)
                } else {
                    Spacer(minLength: length).frame(width: row ? length : 0, height: row ? 0 : length)
                }
            }
        }
    }
}

/// An `Image` (spec §10.5): the core decodes its pixels and hands them to `Presenter::image`; until
/// they arrive, or when they never do (refused, failed, too large), its box is a placeholder.
// shortcut: always the placeholder, as the FFI's `Presenter` doesn't carry `image` yet (NOT-289);
// draw the pixels with `fit` once it does.
private struct ImageView: View {
    let image: Component.Image

    var body: some View {
        RoundedRectangle(cornerRadius: image.radius).fill(.quaternary)
    }
}

/// A component a later ticket draws (NOT-136 to NOT-139): its name in a dashed box.
private struct Placeholder: View {
    let name: String

    var body: some View {
        Text(name)
            .font(.caption2)
            .foregroundStyle(.secondary)
            .padding(.horizontal, 4)
            .overlay(RoundedRectangle(cornerRadius: 4).strokeBorder(.secondary, style: StrokeStyle(lineWidth: 1, dash: [2])))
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

extension Alignment {
    /// Leading and trailing follow the layout direction, as `start` and `end` do.
    fileprivate init(_ align: Component.Overlay.Align) {
        switch align {
        case .topStart: self = .topLeading
        case .top: self = .top
        case .topEnd: self = .topTrailing
        case .start: self = .leading
        case .center: self = .center
        case .end: self = .trailing
        case .bottomStart: self = .bottomLeading
        case .bottom: self = .bottom
        case .bottomEnd: self = .bottomTrailing
        }
    }
}
