/// One modal at a time across the app (spec §15.6): a permission prompt, a notice's alert and the
/// Open panel each run a modal loop, so one shown during another's would nest in it. Each waits
/// for the one up to close, in the order asked, and shows out of the caller's turn.
@MainActor
public final class ModalQueue {
    public typealias Turn = Int

    private let later: @MainActor (@escaping @MainActor () -> Void) -> Void
    private var waiting: [(turn: Turn, show: @MainActor (Turn) -> Void)] = []
    private var current: Turn?
    private var issued = 0

    /// `later` runs a show after the caller's turn: the main queue's next pass, in the app.
    public init(later: @escaping @MainActor (@escaping @MainActor () -> Void) -> Void) {
        self.later = later
    }

    /// Runs `show` once no other modal is up. It gets its turn, to `end` once the modal closes.
    @discardableResult
    public func enqueue(_ show: @escaping @MainActor (Turn) -> Void) -> Turn {
        issued += 1
        waiting.append((issued, show))
        showNext()
        return issued
    }

    /// The modal closed, or should no longer show: one still waiting, or on its way, never shows.
    public func end(_ turn: Turn) {
        waiting.removeAll { $0.turn == turn }
        guard current == turn else { return }
        current = nil
        showNext()
    }

    private func showNext() {
        guard current == nil, !waiting.isEmpty else { return }
        let (turn, show) = waiting.removeFirst()
        current = turn
        later { [self] in if current == turn { show(turn) } }
    }
}
