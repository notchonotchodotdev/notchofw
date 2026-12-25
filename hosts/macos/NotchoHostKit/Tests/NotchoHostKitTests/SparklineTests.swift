import CoreGraphics
import Testing

@testable import NotchoHostKit

// `Sparkline` (spec §10.5): its view strokes and fills what is decided here, in a 1 × 1 box, y down,
// as the simulator's SVG does.

/// `props` (JSON object members) as a `Sparkline` in the expanded slot.
private func sparkline(_ props: String) throws -> Component.Sparkline {
    let json = #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":{"type":"Sparkline","props":{\#(props)}}}}"#
    let node = try #require(RenderFrame(json: json, icons: generatedIcons)?.slots[.expanded] ?? nil)
    guard case .sparkline(let sparkline) = node.component else { throw SparklineError.notASparkline }
    return sparkline
}

private enum SparklineError: Error { case notASparkline }

@Test func aSparklineReadsItsPropsAndDefaults() throws {
    #expect(try sparkline(#""values":[1,2]"#) == Component.Sparkline(values: [1, 2]))
    let all = try sparkline(#""values":[3],"kind":"bar","color":"green","lineWidth":2,"fill":true,"min":0,"max":4"#)
    #expect(all == Component.Sparkline(values: [3], kind: .bar, color: .named("green"), lineWidth: 2, fill: true, min: 0, max: 4))
    let defaults = Component.Sparkline(values: [])
    #expect(
        (defaults.kind, defaults.color, defaults.lineWidth, defaults.fill, defaults.min, defaults.max) == (.line, nil, 1.5, false, nil, nil)
    )
}

@Test func aLineRunsLeftToRightScaledToTheValuesOwnRange() {
    let line = Component.Sparkline(values: [0, 10, 5])
    #expect(line.levels == [0, 1, 0.5])
    #expect(line.points == [CGPoint(x: 0, y: 1), CGPoint(x: 0.5, y: 0), CGPoint(x: 1, y: 0.5)])
    #expect(line.bars.isEmpty)
}

@Test func valuesAreHeldWithinMinAndMaxAndOneBoundTakesTheOtherFromTheValues() {
    #expect(Component.Sparkline(values: [-5, 5, 15], min: 0, max: 10).levels == [0, 0.5, 1])
    #expect(Component.Sparkline(values: [5], min: 0).levels == [1])
    #expect(Component.Sparkline(values: [5], min: 0, max: 20).levels == [0.25])
    #expect(Component.Sparkline(values: [5, 15], max: 10).levels == [0, 1])
}

@Test func noValuesDrawNothingAndSayNothing() {
    let empty = Component.Sparkline(values: [])
    #expect(empty.points.isEmpty)
    #expect(Component.Sparkline(values: [], kind: .bar).bars.isEmpty)
    #expect(empty.summary == nil)
}

@Test func oneValueOrValuesAllEqualDrawAFlatLineAtTheMiddle() {
    #expect(Component.Sparkline(values: [7]).points == [CGPoint(x: 0, y: 0.5), CGPoint(x: 1, y: 0.5)])
    #expect(Component.Sparkline(values: [2, 2, 2]).levels == [0.5, 0.5, 0.5])
    #expect(Component.Sparkline(values: [2, 2], kind: .bar).bars.map(\.minY) == [0.5, 0.5])
}

@Test func barsShareTheWidthFromTheBottomAFifthOfEachShareLeftAsTheGap() {
    let bars = Component.Sparkline(values: [1, 2], kind: .bar)
    #expect(bars.points.isEmpty, "bars draw no line")
    #expect(bars.bars == [CGRect(x: 0.05, y: 1, width: 0.4, height: 0), CGRect(x: 0.55, y: 0, width: 0.4, height: 1)])
}

@Test func aLinesAreaIsFilledOnlyWhenAsked() {
    #expect(Component.Sparkline(values: [1, 2]).area.isEmpty)
    #expect(
        Component.Sparkline(values: [1, 2], fill: true).area == [
            CGPoint(x: 0, y: 1), CGPoint(x: 0, y: 1), CGPoint(x: 1, y: 0), CGPoint(x: 1, y: 1),
        ])
    #expect(Component.Sparkline(values: [], fill: true).area.isEmpty)
}

@Test func theSummarySaysTheLowestHighestAndLastValue() {
    #expect(Component.Sparkline(values: [3, 9, 1, 4]).summary == "Lowest 1, highest 9, last 4")
    #expect(Component.Sparkline(values: [7]).summary == "Lowest 7, highest 7, last 7")
}

@Test func aSparklineIsNotAControl() throws {
    let json = #"{"seq":1,"plugin":"p","revision":1,"slots":{"expanded":{"type":"Sparkline","props":{"values":[1]}}}}"#
    let node = try #require(RenderFrame(json: json, icons: generatedIcons)?.slots[.expanded] ?? nil)
    #expect(!node.isControl)
    #expect(node.focusOrder.isEmpty)
}
