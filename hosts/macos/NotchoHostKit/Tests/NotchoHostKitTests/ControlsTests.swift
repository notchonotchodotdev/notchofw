import Foundation
import Testing

@testable import NotchoHostKit

/// The events a panel's controls sent, and the work they scheduled, run by hand: no clock.
@MainActor
private final class Outlet {
    var sent: [String] = []
    var delays: [TimeInterval] = []
    private var timers: [ControlEvents.Work] = []

    var events: ControlEvents {
        ControlEvents(
            send: { self.sent.append($0) },
            after: { delay, work in
                self.delays.append(delay)
                self.timers.append(work)
            })
    }

    /// Runs the work scheduled so far, as if its time came; only the oldest `count` when given.
    func elapse(_ count: Int? = nil) {
        let due = Array(timers.prefix(count ?? timers.count))
        timers.removeFirst(due.count)
        for work in due { work() }
    }
}

private func uiEvent(_ revision: UInt64, _ handler: String, _ value: UiValue) -> String {
    HostEvents.uiEvent(revision: revision, handler: handler, value: value)
}

private let toggleHandlers = ["onChange": "1.1"]
private let sliderHandlers = ["onChange": "1.2", "onCommit": "1.3"]
private let fieldHandlers = ["onChange": "1.4", "onSubmit": "1.5"]

@Test func aUiEventCarriesItsRevisionHandlerAndValue() {
    #expect(uiEvent(3, "1.2", .bool(true)) == #"{"type":"uiEvent","value":{"handler":"1.2","revision":3,"value":true}}"#)
    #expect(uiEvent(4, "1.3", .number(0.5)) == #"{"type":"uiEvent","value":{"handler":"1.3","revision":4,"value":0.5}}"#)
    #expect(uiEvent(5, "1.4", .text("hi")) == #"{"type":"uiEvent","value":{"handler":"1.4","revision":5,"value":"hi"}}"#)
}

@Test func aButtonPressCarriesANullValue() {
    #expect(uiEvent(6, "1.0", .none) == #"{"type":"uiEvent","value":{"handler":"1.0","revision":6,"value":null}}"#)
}

@MainActor @Test func thePluginsValueIsDrawnUntilTheUserActs() {
    let toggle = ControlInput(false, revision: 1, handlers: toggleHandlers)
    toggle.drawn(true, revision: 2, handlers: toggleHandlers)
    #expect(toggle.value)
    toggle.drawn(false, revision: 2, handlers: toggleHandlers)
    #expect(!toggle.value, "with no event sent, even the same revision is drawn")
}

/// The Toggle flips at once and reconciles with the plugin's next render (spec §10.5).
@MainActor @Test func theTogglesOptimisticFlipReconcilesWithTheNextRender() {
    let outlet = Outlet()
    let toggle = ControlInput(false, revision: 4, handlers: toggleHandlers)
    toggle.change(true, outlet.events)
    #expect(toggle.value, "flipped before the plugin answers")
    #expect(outlet.sent == [uiEvent(4, "1.1", .bool(true))])
    toggle.drawn(false, revision: 4, handlers: toggleHandlers)
    #expect(toggle.value, "the tree the event came from is older than the flip")
    toggle.drawn(false, revision: 5, handlers: toggleHandlers)
    #expect(!toggle.value, "the plugin refused: its newer render wins")
}

@MainActor @Test func aControlWithoutItsHandlerSendsNothingAndKeepsDrawingThePlugin() {
    let outlet = Outlet()
    let toggle = ControlInput(false, revision: 1, handlers: [:])
    toggle.change(true, outlet.events)
    #expect(outlet.sent.isEmpty)
    toggle.drawn(false, revision: 1, handlers: [:])
    #expect(!toggle.value, "no event went out, so the plugin's value stays the truth")
}

@MainActor @Test func eventsUseTheHandlersAndRevisionOfTheLatestTree() {
    let outlet = Outlet()
    let toggle = ControlInput(false, revision: 1, handlers: [:])
    toggle.drawn(false, revision: 7, handlers: ["onChange": "2.9"])
    toggle.change(true, outlet.events)
    #expect(outlet.sent == [uiEvent(7, "2.9", .bool(true))])
}

/// A late echo of the plugin's value while the user drags is ignored (spec §10.5).
@MainActor @Test func aLateEchoWhileDraggingIsIgnored() {
    let outlet = Outlet()
    let slider = ControlInput(0.0, revision: 1, handlers: sliderHandlers)
    slider.drag(0.5, outlet.events)
    slider.drawn(0.2, revision: 9, handlers: sliderHandlers)
    #expect(slider.value == 0.5, "the user owns the value while dragging, however new the tree")
    slider.commit(outlet.events)
    slider.drawn(0.2, revision: 9, handlers: sliderHandlers)
    #expect(slider.value == 0.5, "not newer than the commit's tree")
    slider.drawn(0.7, revision: 10, handlers: sliderHandlers)
    #expect(slider.value == 0.7)
}

/// `Slider.onChange` is throttled to 30 a second on the trailing edge, with the latest value.
@MainActor @Test func dragsAreThrottledOnTheTrailingEdge() {
    let outlet = Outlet()
    let slider = ControlInput(0.0, revision: 2, handlers: sliderHandlers)
    slider.drag(0.1, outlet.events)
    slider.drag(0.2, outlet.events)
    slider.drag(0.3, outlet.events)
    #expect(outlet.sent.isEmpty, "nothing before the interval ends")
    #expect(outlet.delays == [1.0 / 30], "one flush scheduled")
    outlet.elapse()
    #expect(outlet.sent == [uiEvent(2, "1.2", .number(0.3))])
    slider.drag(0.4, outlet.events)
    #expect(outlet.delays.count == 2, "the next move schedules the next flush")
    outlet.elapse()
    #expect(outlet.sent.last == uiEvent(2, "1.2", .number(0.4)))
}

/// `onCommit` always fires at the end of a drag, after the change still waiting.
@MainActor @Test func onCommitAlwaysFiresAfterThePendingChange() {
    let outlet = Outlet()
    let slider = ControlInput(0.0, revision: 3, handlers: sliderHandlers)
    slider.drag(0.6, outlet.events)
    slider.commit(outlet.events)
    #expect(outlet.sent == [uiEvent(3, "1.2", .number(0.6)), uiEvent(3, "1.3", .number(0.6))])
    outlet.elapse()
    #expect(outlet.sent.count == 2, "the flush already went out")
    slider.commit(outlet.events)
    #expect(outlet.sent.count == 3, "a release without a move sends no change")
    #expect(outlet.sent.last == uiEvent(3, "1.3", .number(0.6)), "but commits too")
}

@MainActor @Test func aStaleFlushFromAnEarlierDragSendsNothing() {
    let outlet = Outlet()
    let slider = ControlInput(0.0, revision: 3, handlers: sliderHandlers)
    slider.drag(0.1, outlet.events)
    slider.commit(outlet.events)
    slider.drag(0.2, outlet.events)
    outlet.elapse(1)
    #expect(outlet.sent.count == 2, "the first drag's flush comes too early for the second")
    outlet.elapse()
    #expect(outlet.sent == [uiEvent(3, "1.2", .number(0.1)), uiEvent(3, "1.3", .number(0.1)), uiEvent(3, "1.2", .number(0.2))])
}

@MainActor @Test func onCommitFiresWithoutAnOnChangeHandler() {
    let outlet = Outlet()
    let slider = ControlInput(0.0, revision: 1, handlers: ["onCommit": "1.3"])
    slider.drag(0.4, outlet.events)
    outlet.elapse()
    slider.commit(outlet.events)
    #expect(outlet.sent == [uiEvent(1, "1.3", .number(0.4))])
}

/// A TextField sends no `onChange` during IME composition, then one at its end (spec §10.5).
@MainActor @Test func imeCompositionSendsOneChangeAtItsEnd() {
    let outlet = Outlet()
    let field = ControlInput("", revision: 1, handlers: fieldHandlers)
    field.compose("に")
    field.compose("にほ")
    field.drawn("x", revision: 2, handlers: fieldHandlers)
    field.submit(outlet.events)
    #expect(outlet.sent.isEmpty, "nothing while composing, Return included")
    #expect(field.value == "にほ", "the plugin's value waits")
    field.change("日本", outlet.events)
    field.submit(outlet.events)
    #expect(outlet.sent == [uiEvent(2, "1.4", .text("日本")), uiEvent(2, "1.5", .text("日本"))])
}

@MainActor @Test func typingSendsEachChange() {
    let outlet = Outlet()
    let field = ControlInput("", revision: 1, handlers: fieldHandlers)
    field.change("a", outlet.events)
    field.change("ab", outlet.events)
    #expect(outlet.sent == [uiEvent(1, "1.4", .text("a")), uiEvent(1, "1.4", .text("ab"))])
}

@Test func aNodeWithAHandlerIsEnabled() throws {
    let icons = IconMap()
    let frame = try #require(
        RenderFrame(
            json: #"{"plugin":"p","revision":1,"slots":{"expanded":{"type":"Stack","props":{},"children":["#
                + #"{"type":"Button","props":{"label":"Go"},"handlers":{"onPress":"1.1"}},{"type":"Button","props":{"label":"Off"}}]}}}"#,
            icons: icons))
    let buttons = try #require(frame.slots[.expanded] ?? nil).children
    #expect(buttons.map(\.isEnabled) == [true, false])
}

@MainActor @Test func aSliderMovedByKeyboardOrVoiceOverSendsChangeAndCommitAndIsNotHeld() {
    let (slider, outlet) = (ControlInput(0.2, revision: 3, handlers: sliderHandlers), Outlet())
    slider.slide(0.3, outlet.events)
    #expect(outlet.sent == [uiEvent(3, "1.2", .number(0.3)), uiEvent(3, "1.3", .number(0.3))])
    #expect(outlet.delays.isEmpty, "not throttled")
    slider.drawn(0.4, revision: 4, handlers: sliderHandlers)
    #expect(slider.value == 0.4, "not held: the plugin's newer value is drawn")
}

@MainActor @Test func aSliderDraggedBetweenEditingEventsIsHeldThenCommitted() {
    let (slider, outlet) = (ControlInput(0.2, revision: 3, handlers: sliderHandlers), Outlet())
    slider.editing(true, outlet.events)
    slider.slide(0.3, outlet.events)
    slider.drawn(0.9, revision: 4, handlers: sliderHandlers)
    #expect(slider.value == 0.3, "held while dragged")
    #expect(outlet.sent.isEmpty, "throttled")
    slider.editing(false, outlet.events)
    #expect(outlet.sent == [uiEvent(4, "1.2", .number(0.3)), uiEvent(4, "1.3", .number(0.3))])
    slider.slide(0.5, outlet.events)
    #expect(outlet.sent.count == 4, "a key press after the drag is not held")
}

@MainActor @Test func aLateEchoOfAnEarlierKeystrokeKeepsTheTextTypedSince() {
    let outlet = Outlet()
    let field = ControlInput("", revision: 1, handlers: fieldHandlers)
    for text in ["h", "he", "hel"] { field.change(text, outlet.events) }
    field.drawn("h", revision: 2, handlers: fieldHandlers)
    #expect(field.value == "hel", "the answer to h is older than he and hel")
    field.drawn("he", revision: 3, handlers: fieldHandlers)
    #expect(field.value == "hel")
    field.drawn("hel", revision: 4, handlers: fieldHandlers)
    #expect(field.value == "hel", "caught up")
    field.drawn("x", revision: 5, handlers: fieldHandlers)
    #expect(field.value == "x", "nothing unanswered: the plugin's value")
}

/// A field sent `v0` to `v64` and drawn none of them back yet.
@MainActor private func typed65Unanswered() -> ControlInput<String> {
    let (outlet, field) = (Outlet(), ControlInput("", revision: 1, handlers: fieldHandlers))
    for i in 0...64 { field.change("v\(i)", outlet.events) }
    return field
}

@MainActor @Test func onlyTheNewest64UnansweredValuesAreKept() {
    let oldest = typed65Unanswered()
    oldest.drawn("v0", revision: 2, handlers: fieldHandlers)
    #expect(oldest.value == "v0", "the oldest went: taken as the plugin's")
    let kept = typed65Unanswered()
    kept.drawn("v1", revision: 2, handlers: fieldHandlers)
    #expect(kept.value == "v64", "still kept: a late answer")
}

@MainActor @Test func aValueThePluginChangedIsTaken() {
    let outlet = Outlet()
    let field = ControlInput("", revision: 1, handlers: fieldHandlers)
    field.change("h", outlet.events)
    field.change("hi", outlet.events)
    field.drawn("H", revision: 2, handlers: fieldHandlers)
    #expect(field.value == "H", "uppercased: not an echo")
    field.drawn("HI", revision: 3, handlers: fieldHandlers)
    #expect(field.value == "HI")
}

@MainActor @Test func submitClearingTheFieldIsTaken() {
    let outlet = Outlet()
    let field = ControlInput("", revision: 1, handlers: fieldHandlers)
    field.change("h", outlet.events)
    field.change("hi", outlet.events)
    field.submit(outlet.events)
    field.drawn("h", revision: 2, handlers: fieldHandlers)
    #expect(field.value == "hi", "the submit's own value adds no older one")
    field.drawn("", revision: 3, handlers: fieldHandlers)
    #expect(field.value == "", "cleared on submit")
}

@MainActor @Test func theSameValueTypedTwiceWaitsForItsOwnAnswer() {
    let outlet = Outlet()
    let field = ControlInput("", revision: 1, handlers: fieldHandlers)
    for text in ["a", "ab", "a"] { field.change(text, outlet.events) }
    field.drawn("a", revision: 2, handlers: fieldHandlers)
    #expect(field.value == "a")
    field.drawn("ab", revision: 3, handlers: fieldHandlers)
    #expect(field.value == "a", "the answer to ab is older than the second a")
    field.drawn("a", revision: 4, handlers: fieldHandlers)
    field.drawn("b", revision: 5, handlers: fieldHandlers)
    #expect(field.value == "b", "all answered")
}

@MainActor @Test func aLateEchoAfterACompositionKeepsItsResult() {
    let outlet = Outlet()
    let field = ControlInput("", revision: 1, handlers: fieldHandlers)
    field.change("a", outlet.events)
    field.compose("aに")
    field.drawn("a", revision: 2, handlers: fieldHandlers)
    #expect(field.value == "aに", "held while composing")
    field.change("a日", outlet.events)
    field.drawn("a", revision: 3, handlers: fieldHandlers)
    #expect(field.value == "a日", "the answer to a is older than the result")
}

@MainActor @Test func aQuickSecondFlipOutlivesTheAnswerToTheFirst() {
    let outlet = Outlet()
    let toggle = ControlInput(false, revision: 1, handlers: toggleHandlers)
    toggle.change(true, outlet.events)
    toggle.change(false, outlet.events)
    toggle.drawn(true, revision: 2, handlers: toggleHandlers)
    #expect(!toggle.value)
    toggle.drawn(false, revision: 3, handlers: toggleHandlers)
    toggle.drawn(true, revision: 4, handlers: toggleHandlers)
    #expect(toggle.value, "answered: the plugin's flip is drawn")
}

@MainActor @Test func aSliderKeepsItsLastValueOverAnEarlierAnswer() {
    let outlet = Outlet()
    let slider = ControlInput(0.0, revision: 1, handlers: sliderHandlers)
    slider.slide(0.3, outlet.events)
    slider.slide(0.4, outlet.events)
    slider.drawn(0.3, revision: 2, handlers: sliderHandlers)
    #expect(slider.value == 0.4, "the answer to 0.3 is older")
    slider.drawn(0.4, revision: 3, handlers: sliderHandlers)
    slider.slide(0.5, outlet.events)
    slider.drawn(0.4, revision: 4, handlers: sliderHandlers)
    #expect(slider.value == 0.4, "0.4 was answered (its commit adds no second one): the plugin refused 0.5")
}

@MainActor @Test func theAnswerToTheLatestValueSentIsDrawnOverAChangeNeverSent() {
    let outlet = Outlet()
    let field = ControlInput("", revision: 1, handlers: ["onSubmit": "1.5"])
    field.change("x", outlet.events)
    field.submit(outlet.events)
    field.change("xy", outlet.events)
    field.drawn("x", revision: 2, handlers: ["onSubmit": "1.5"])
    #expect(field.value == "x", "no onChange: the plugin's value stays the truth")
}
