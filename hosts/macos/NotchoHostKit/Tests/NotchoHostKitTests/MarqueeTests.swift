import CoreGraphics
import Foundation
import Testing

@testable import NotchoHostKit

// `Text.marquee` (spec §10.5): its view moves the text by what is decided here.

/// `props` (JSON object members) as a `Text` in the expanded slot.
private func text(_ props: String) throws -> Component.Text {
    let json = #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":{"type":"Text","props":{"value":"Song",\#(props)}}}}"#
    let node = try #require(RenderFrame(json: json, icons: generatedIcons)?.slots[.expanded] ?? nil)
    guard case .text(let text) = node.component else { throw MarqueeError.notAText }
    return text
}

private enum MarqueeError: Error { case notAText }

@Test func aTextReadsItsMarquee() throws {
    #expect(try text("").marquee == nil)
    #expect(try text(#""marquee":false"#).marquee == nil)
    #expect(try text(#""marquee":true"#).marquee == Component.Text.Marquee())
    #expect(try text(#""marquee":{}"#).marquee == Component.Text.Marquee(speed: 30, delay: 1.5))
    #expect(try text(#""marquee":{"speed":60,"delay":0}"#).marquee == Component.Text.Marquee(speed: 60, delay: 0))
}

@Test func textThatFitsDoesNotScroll() {
    let marquee = Component.Text.Marquee()
    #expect(!marquee.scrolls(textWidth: 80, boxWidth: 80))
    #expect(marquee.offset(elapsed: 10, textWidth: 80, boxWidth: 100) == 0)
    #expect(marquee.scrolls(textWidth: 81, boxWidth: 80))
}

@Test func itWaitsItsDelayThenMovesAtItsSpeedAndLoopsPastTheGap() {
    let marquee = Component.Text.Marquee(speed: 30, delay: 1.5)
    #expect(marquee.offset(elapsed: 0, textWidth: 200, boxWidth: 100) == 0, "at t = 0, as snapshots draw it")
    #expect(marquee.offset(elapsed: 1.5, textWidth: 200, boxWidth: 100) == 0)
    #expect(marquee.offset(elapsed: 2.5, textWidth: 200, boxWidth: 100) == 30)
    // One loop is the text and the gap: 224 pt, then it starts again where the copy took its place.
    #expect(Component.Text.Marquee.gap == 24)
    #expect(marquee.offset(elapsed: 1.5 + 224 / 30.0, textWidth: 200, boxWidth: 100) < 0.001)
    #expect(abs(marquee.offset(elapsed: 1.5 + 234 / 30.0, textWidth: 200, boxWidth: 100) - 10) < 0.001)
}

@Test func withNoDelayItMovesAtOnce() {
    #expect(Component.Text.Marquee(speed: 10, delay: 0).offset(elapsed: 1, textWidth: 200, boxWidth: 100) == 10)
}
