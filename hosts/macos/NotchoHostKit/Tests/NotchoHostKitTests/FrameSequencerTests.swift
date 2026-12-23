import Foundation
import Testing

@testable import NotchoHostKit

private func state(_ seq: UInt64, display: String = "A") -> String {
    #"{"seq":\#(seq),"state":{"type":"idle"},"display":"\#(display)","frame":{"x":0,"y":0,"width":1,"height":1}}"#
}

private func render(_ seq: UInt64, plugin: String = "p") -> String {
    #"{"seq":\#(seq),"plugin":"\#(plugin)","revision":1,"slots":{}}"#
}

@Test func framesNameTheirStreamAndNumber() {
    #expect(Frame(state: state(3)) == Frame(stream: .state(display: "A"), seq: 3, json: state(3)))
    #expect(Frame(render: render(4)) == Frame(stream: .render(plugin: "p"), seq: 4, json: render(4)))
}

@Test(arguments: ["", "{", #"{"seq":1}"#, #"{"seq":-1,"display":"A"}"#, #"{"seq":"1","display":"A"}"#])
func aFrameWithoutAHeaderIsDropped(json: String) {
    #expect(Frame(state: json) == nil)
    #expect(Frame(render: json) == nil)
}

/// The protocol's `FrameGate` (spec §5.1 rule 4): newer than the last applied in the same stream.
@Test func theGateDropsStaleFramesPerStream() {
    var gate = FrameGate()
    let answers = [
        gate.accept(.state(display: "A"), seq: 5),  // a stream's first frame is applied
        gate.accept(.state(display: "A"), seq: 3),  // out of order: older
        gate.accept(.state(display: "A"), seq: 5),  // the same frame again
        gate.accept(.state(display: "B"), seq: 4),  // another display is another stream
        gate.accept(.render(plugin: "A"), seq: 2),  // a render stream is apart from a state stream
        gate.accept(.state(display: "A"), seq: 6),
    ]
    #expect(answers == [true, false, false, true, true, true])
}

/// Collects what the sequencer delivers, on the main actor.
@MainActor
private final class Delivered {
    var frames: [Frame] = []
    var onMain = true
    var waiter: (count: Int, done: CheckedContinuation<Void, Never>)?

    func take(_ frame: Frame) {
        onMain = onMain && Thread.isMainThread
        frames.append(frame)
        if let waiter, frames.count == waiter.count {
            self.waiter = nil
            waiter.done.resume()
        }
    }

    func wait(for count: Int) async {
        guard frames.count < count else { return }
        await withCheckedContinuation { waiter = (count, $0) }
    }
}

@MainActor
@Test func aBurstOfAThousandFramesArrivesOnTheMainActorInOrder() async {
    let delivered = Delivered()
    let sequencer = FrameSequencer { delivered.take($0) }
    await Task.detached {
        for seq in 1...1000 { sequencer.submit(Frame(state: state(UInt64(seq)))!) }
    }.value
    await delivered.wait(for: 1000)
    #expect(delivered.frames.map(\.seq) == Array(1...1000))
    #expect(delivered.onMain)
}

@MainActor
@Test func outOfOrderFramesAreDroppedAndOtherStreamsKept() async {
    let delivered = Delivered()
    let sequencer = FrameSequencer { delivered.take($0) }
    for frame in [Frame(state: state(5)), Frame(state: state(3)), Frame(render: render(4)), Frame(state: state(6))] {
        sequencer.submit(frame!)
    }
    await delivered.wait(for: 3)
    #expect(delivered.frames.map(\.seq) == [5, 4, 6])
    sequencer.submit(Frame(state: state(2))!)
    sequencer.submit(Frame(state: state(7))!)
    await delivered.wait(for: 4)
    #expect(delivered.frames.map(\.seq) == [5, 4, 6, 7], "a later drain still remembers what was applied")
}

@MainActor
@Test func aLoneFrameIsDeliveredWithoutWaitingForAnother() async {
    let delivered = Delivered()
    let sequencer = FrameSequencer { delivered.take($0) }
    sequencer.submit(Frame(render: render(1))!)
    await delivered.wait(for: 1)
    #expect(delivered.frames.map(\.seq) == [1])
}
