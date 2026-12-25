import NotchoHostKit
import SwiftUI

// The notch's own drawing (spec §9.1, §15.5): raw SwiftUI calls only, in this module so the
// snapshot tests draw the shape with the slots in it (spec §17). The app's panels observe their
// model and draw this.

/// The notch, panel-local from the top-left corner like SwiftUI's own space: the shape `look` asks
/// for, filled, stroked and casting its shadow, with `content`'s trees in its slots; nothing while
/// hidden (`nil`). Bumping `fade` cross-fades to a new look rather than moving to it.
public struct NotchDrawing: View {
    let look: NotchLook?
    let content: PanelContent
    let fade: Int

    public init(look: NotchLook?, content: PanelContent, fade: Int = 0) {
        (self.look, self.content, self.fade) = (look, content, fade)
    }

    public var body: some View {
        ZStack(alignment: .topLeading) {
            if let look {
                NotchFill(look: look).id(fade).transition(.opacity)
                SlotsView(content: content, look: look)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

/// The shape filled with the background, stroked with the border, and casting the shadow.
struct NotchFill: View {
    let look: NotchLook

    var body: some View {
        let outline = NotchOutline(look.shape)
        outline.fill(Color(look.background))
            .overlay {
                if let border = look.border { outline.stroke(Color(border.color), lineWidth: border.width) }
            }
            .shadow(color: .black.opacity(Double(look.shadow?.opacity ?? 0)), radius: look.shadow?.radius ?? 0)
    }
}

/// `NotchShape.outline` as a SwiftUI shape whose frame and radii animate together.
nonisolated struct NotchOutline: Shape {
    var frame: CGRect
    var top: CGFloat
    var bottom: CGFloat

    init(_ shape: NotchShape) {
        (frame, top, bottom) = (shape.frame, shape.top, shape.bottom)
    }

    var animatableData: AnimatablePair<CGRect.AnimatableData, AnimatablePair<CGFloat, CGFloat>> {
        get { AnimatablePair(frame.animatableData, AnimatablePair(top, bottom)) }
        set {
            frame.animatableData = newValue.first
            (top, bottom) = (newValue.second.first, newValue.second.second)
        }
    }

    func path(in _: CGRect) -> Path {
        Path(NotchShape(frame: frame, top: top, bottom: bottom).outline)
    }
}
