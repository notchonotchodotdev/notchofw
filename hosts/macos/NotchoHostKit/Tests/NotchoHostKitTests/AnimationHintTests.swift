import Foundation
import Testing

@testable import NotchoHostKit

// The `animation` prop (spec §10.5): its view draws what is decided here.

/// `node` (JSON) as the expanded slot's tree.
private func tree(_ node: String) throws -> RenderNode {
    let frame = RenderFrame(json: #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":\#(node)}}"#, icons: generatedIcons)
    return try #require(frame?.slots[.expanded] ?? nil)
}

@Test func aNodeReadsItsAnimationNoneWhenLeftOut() throws {
    #expect(try tree(#"{"type":"Stack","props":{}}"#).animation == .none)
    #expect(try tree(#"{"type":"Stack","props":{"animation":"shimmer"}}"#).animation == .shimmer)
    #expect(try tree(#"{"type":"Icon","props":{"name":"circle-filled","animation":"pulse"}}"#).animation == .pulse)
}

@Test func aPulseFadesToFortyPercentHalfwayAndBackEachPeriod() {
    #expect(AnimationHint.period == 1.5)
    #expect(AnimationHint.pulse.opacity(elapsed: 0) == 1, "at t = 0, as snapshots draw it")
    #expect(abs(AnimationHint.pulse.opacity(elapsed: 0.75) - 0.4) < 0.0001)
    #expect(abs(AnimationHint.pulse.opacity(elapsed: 1.5) - 1) < 0.0001)
    #expect(abs(AnimationHint.pulse.opacity(elapsed: 0.375) - 0.7) < 0.0001)
}

@Test func onlyAPulseFades() {
    #expect(AnimationHint.none.opacity(elapsed: 0.75) == 1)
    #expect(AnimationHint.shimmer.opacity(elapsed: 0.75) == 1)
}

/// The shimmer's band: a mask three widths wide, from two widths left of the box (its band off the
/// box's left) to none (off its right), as the simulator's `mask-position` 100 % to 0 %.
@Test func aShimmersMaskSweepsLeftToRightEachPeriod() {
    #expect(AnimationHint.shimmer.maskOffset(elapsed: 0) == -2, "at t = 0 the band is off the box")
    #expect(abs(AnimationHint.shimmer.maskOffset(elapsed: 0.75) + 1) < 0.0001)
    #expect(abs(AnimationHint.shimmer.maskOffset(elapsed: 1.5) + 2) < 0.0001, "and starts again")
}
