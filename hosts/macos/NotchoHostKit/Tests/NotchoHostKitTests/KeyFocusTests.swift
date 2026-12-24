import Testing

@testable import NotchoHostKit

@Test func theHotkeyMakesThePanelKeyEvenOverAnotherAppsModal() {
    // The core opens a hotkey panel focused; a non-activating panel takes key status whatever the
    // active app shows, so the policy needs nothing about it.
    var focus = KeyFocus()
    #expect(focus.panel(open: true, focused: true) == [.becomeKey])
    #expect(focus.isKey)
    #expect(focus.panel(open: true, focused: true).isEmpty, "each frame repeats it; it is done once")
}

@Test func aHoverOpenedPanelLeavesTheKeyboardToTheUsersApp() {
    var focus = KeyFocus()
    #expect(focus.panel(open: true, focused: false).isEmpty)
    #expect(!focus.isKey)
}

@Test func aClickInsideFocusesThePanelTheCoreOpened() {
    var focus = KeyFocus()
    _ = focus.panel(open: true, focused: false)
    #expect(focus.panel(open: true, focused: true) == [.becomeKey])
}

@Test func collapsingGivesFocusBackToThePreviousApp() {
    var focus = KeyFocus()
    _ = focus.panel(open: true, focused: true)
    #expect(focus.panel(open: false, focused: false) == [.resignKey])
    #expect(!focus.isKey)
    #expect(focus.panel(open: false, focused: false).isEmpty)
}

@Test func aTextFieldTakesTheKeyboardAndKeepsItWhenThePointerLeaves() {
    var focus = KeyFocus()
    _ = focus.panel(open: true, focused: false)
    #expect(focus.textField(focused: true) == [.becomeKey, .reportFocus(true)])
    // The pointer leaves: the core keeps a focused panel open, and its frames say so.
    #expect(focus.panel(open: true, focused: true).isEmpty)
    #expect(focus.isKey)
    #expect(focus.textField(focused: false).isEmpty, "leaving the field keeps the panel key")
    #expect(focus.isKey)
}

@Test func aTextFieldInAKeyPanelNeedsNothingMore() {
    var focus = KeyFocus()
    _ = focus.panel(open: true, focused: true)
    #expect(focus.textField(focused: true).isEmpty)
}

@Test func clickingAnotherAppTellsTheCoreFocusWasLost() {
    var focus = KeyFocus()
    _ = focus.panel(open: true, focused: true)
    _ = focus.textField(focused: true)
    #expect(focus.resignedKey() == [.reportFocus(false)])
    #expect(!focus.isKey)
    #expect(focus.route(.left) == .core, "the field lost focus with the panel")
    #expect(focus.resignedKey().isEmpty)
    #expect(focus.panel(open: false, focused: false).isEmpty, "already resigned")
}

@Test(arguments: [
    (HostKey.escape, KeyRoute.core),  // collapses a focused panel (spec §8.3)
    (.left, .core),  // turns the page (spec §9.2)
    (.right, .core),
    (.tab, .view),  // moves focus between the controls, in tree order
    (.return, .core),
    (.character("a"), .core),
    (.function(5), .core),
])
func keysGoToTheCoreExceptTab(key: HostKey, route: KeyRoute) {
    var focus = KeyFocus()
    _ = focus.panel(open: true, focused: true)
    #expect(focus.route(key) == route)
}

@Test(arguments: [
    (HostKey.escape, KeyRoute.core),
    (.left, .view),  // moves the caret, not the page
    (.right, .view),
    (.tab, .view),
    (.return, .view),
    (.character("a"), .view),
    (.function(5), .view),
])
func aFocusedTextFieldKeepsItsKeysButEscape(key: HostKey, route: KeyRoute) {
    var focus = KeyFocus()
    _ = focus.textField(focused: true)
    #expect(focus.route(key) == route)
}

@Test func collapsingClearsTheTextFieldsFocus() {
    var focus = KeyFocus()
    _ = focus.textField(focused: true)
    _ = focus.panel(open: false, focused: false)
    _ = focus.panel(open: true, focused: true)
    #expect(focus.route(.left) == .core)
}

@Test func aFocusedFrameStillInFlightDoesNotTakeTheKeyboardBack() {
    // The user clicks another app while the hotkey panel opens; the core's next frame, sent before it
    // handled Focus(false), still says focused. It must not take the keyboard from that app.
    var focus = KeyFocus()
    _ = focus.panel(open: true, focused: true)
    #expect(focus.resignedKey() == [.reportFocus(false)])
    #expect(focus.panel(open: true, focused: true).isEmpty)
    #expect(!focus.isKey)
    // Once the core has caught up (unfocused), a click inside focuses the panel again.
    #expect(focus.panel(open: true, focused: false).isEmpty)
    #expect(focus.panel(open: true, focused: true) == [.becomeKey])
}

@Test func collapsingClearsAFocusTheSystemTookAway() {
    var focus = KeyFocus()
    _ = focus.panel(open: true, focused: true)
    _ = focus.resignedKey()
    _ = focus.panel(open: false, focused: false)
    #expect(focus.panel(open: true, focused: true) == [.becomeKey])
}
