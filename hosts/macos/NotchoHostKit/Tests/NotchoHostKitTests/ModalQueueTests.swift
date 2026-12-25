import Testing

@testable import NotchoHostKit

/// A queue whose shows run when `run()` says, as the main queue runs them after the caller's turn.
@MainActor
private final class Later {
    var held: [@MainActor () -> Void] = []
    lazy var queue = ModalQueue { [unowned self] in held.append($0) }

    func run() {
        let shows = held
        held = []
        for show in shows { show() }
    }
}

@MainActor @Test func aModalShowsAfterTheCallersTurn() {
    let later = Later()
    var shown: [String] = []
    later.queue.enqueue { _ in shown.append("prompt") }
    #expect(shown.isEmpty)
    later.run()
    #expect(shown == ["prompt"])
}

/// A prompt asked while a notice's alert is up, or a notice while a prompt is, waits its turn.
@MainActor @Test func aModalWaitsForTheOneUpToClose() {
    let later = Later()
    var shown: [String] = []
    var turns: [ModalQueue.Turn] = []
    for name in ["notice", "prompt", "open panel"] {
        later.queue.enqueue { turn in
            shown.append(name)
            turns.append(turn)
        }
    }
    later.run()
    #expect(shown == ["notice"])
    later.queue.end(turns[0])
    later.run()
    #expect(shown == ["notice", "prompt"], "in the order asked")
    later.queue.end(turns[1])
    later.run()
    #expect(shown == ["notice", "prompt", "open panel"])
}

@MainActor @Test func aModalEndedBeforeItShowsNeverShows() {
    let later = Later()
    var shown: [String] = []
    let first = later.queue.enqueue { _ in shown.append("first") }
    later.queue.end(first)
    let waiting = later.queue.enqueue { _ in shown.append("waiting") }
    let last = later.queue.enqueue { turn in
        shown.append("last")
        later.queue.end(turn)
    }
    #expect(waiting != last)
    later.queue.end(waiting)
    later.run()
    #expect(shown == ["last"], "ended while its show was on its way, or while it waited")
    later.queue.end(last)
    later.queue.end(99)
    later.run()
    #expect(shown == ["last"], "ending twice or a turn never given does nothing")
}
