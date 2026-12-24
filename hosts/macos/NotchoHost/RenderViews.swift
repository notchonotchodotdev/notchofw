import NotchoHostKit
import SwiftUI

// The native renderer (spec §10.4–§10.6): one view per component over NotchoHostKit's view model,
// whose `StackPlan` and `Layout` decide the layout. Raw SwiftUI calls only; manual QA.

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
