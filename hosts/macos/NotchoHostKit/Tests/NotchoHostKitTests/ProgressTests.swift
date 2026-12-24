import Testing

@testable import NotchoHostKit

@Test func progressWithoutAValueIsIndeterminate() {
    #expect(Component.ProgressBar().fraction == nil)
    #expect(Component.ProgressRing().fraction == nil)
}

@Test(arguments: [(0.0, 0.0), (1, 1), (0.4, 0.4), (-0.5, 0), (1.5, 1)])
func progressIsClampedToZeroThroughOne(value: Double, fraction: Double) {
    #expect(Component.ProgressBar(value: value).fraction == fraction)
    #expect(Component.ProgressRing(value: value).fraction == fraction)
}

@Test func anIndeterminateRingDrawsAQuarterArc() {
    #expect(Component.ProgressRing().arc == 0.25)
    #expect(Component.ProgressRing(value: 0).arc == 0)
    #expect(Component.ProgressRing(value: 2).arc == 1)
}
