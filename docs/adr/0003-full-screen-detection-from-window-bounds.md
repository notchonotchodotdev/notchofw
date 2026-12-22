# 0003. Full-screen detection from on-screen window bounds

- **Status:** Accepted
- **Date:** 2026-12-22
- **Ticket:** NOT-8 (S-2)

## Context

When the "hide in full screen" setting is on, the notch hides while a full-screen app is showing (spec §8.3, §15.4). The host runs in the App Sandbox and must not ask for Screen Recording or Accessibility permission. If no reliable method exists, the setting ships off by default.

Spike S-2 built a throwaway sandboxed probe (bundle `dev.notchonotcho.spike.s2`) and a helper app that shows a window in three ways: native full screen (`toggleFullScreen`), a borderless window covering a whole display, and a zoomed window filling the visible frame. On every signal below the probe logged, per display:

- `CGWindowListCopyWindowInfo(.optionOnScreenOnly, .excludeDesktopElements)`: is there a layer-0 window, not our own, whose bounds equal the display's frame?
- `NSScreen.visibleFrame` against `frame`: is the menu bar gone?
- `NSMenu.menuBarVisible()`.

Signals: `NSWorkspace.activeSpaceDidChangeNotification`, `NSWorkspace.didActivateApplicationNotification`, `NSApplication.didChangeScreenParametersNotification`, re-checks 0.3 s and 1 s after each, and a 2 s timer to catch anything they missed. Runs were on macOS 27.2 with two external displays.

| Scenario                                                            | Truth                | Window bounds          | `visibleFrame` | `menuBarVisible()` |
| ------------------------------------------------------------------- | -------------------- | ---------------------- | -------------- | ------------------ |
| Nothing full screen                                                 | none                 | none ✓                 | none ✓         | visible            |
| Native full screen on display 1, then on display 2                  | that display         | that display ✓         | missed         | always visible     |
| Full screen on display 1, another app focused on display 2          | display 1            | display 1 ✓            | missed         | always visible     |
| Swipe from the full-screen space to the desktop, and back (by hand) | none, then display 1 | none, then display 1 ✓ | missed         | always visible     |
| Borderless window covering display 2                                | display 2            | display 2 ✓            | missed         | always visible     |
| Zoomed window (fills the visible frame, not full screen)            | none                 | none ✓                 | none ✓         | visible            |
| Quitting a full-screen app                                          | none                 | none ✓ (see below)     | none ✓         | visible            |

Findings:

- `CGWindowListCopyWindowInfo` works in the App Sandbox with no permission prompt. Window bounds, layer and owner are available without Screen Recording; only window titles are withheld.
- `visibleFrame` and `menuBarVisible()` never changed, so they are useless here.
- Every change arrived with a space or activation notification, and the first check after the notification was already correct. The 0.3 s and 1 s re-checks and the timer never disagreed with it.
- While a full-screen app quits, the Window Server owns a full-display window for a few milliseconds (seen in both runs), followed at once by a correct notification.
- A borderless covering window that appears without its app becoming active (the helper's activation was refused) sends no notification. The timer found it.
- "Frontmost app" is the wrong question: with full screen on one display and another app focused on the other display, the full-screen app is not frontmost but still covers its display.

## Decision

We will treat a display as being in full screen when an on-screen, layer-0 window covers its whole frame, owned neither by Notcho nor by the Window Server. The decision is per display: the notch on that display hides, and notches on other displays stay.

- The adapter reads `CGWindowListCopyWindowInfo` on `activeSpaceDidChangeNotification`, `didActivateApplicationNotification` and `didChangeScreenParametersNotification`. It doesn't poll.
- A pure function in `NotchoHostKit` takes the window list (bounds, layer, owner) and the displays, and returns the set of displays in full screen. Coordinate conversion from AppKit to the window list's top-left origin lives there too.
- The method is reliable, so "hide in full screen" ships on by default.

## Alternatives considered

- **`visibleFrame` or `menuBarVisible()`**: rejected. Neither changed in any scenario.
- **Frontmost app's windows only**: rejected. It misses full screen on a display the user isn't working on.
- **Private CoreGraphics Spaces calls**: rejected. They are private API that can break with any macOS update and would put a Mac App Store release at risk.
- **Polling**: not needed for native full screen, which always switches space. A borderless covering window shown without activating its app is not noticed until the next notification. We accept that rather than wake the app on a timer.

## Consequences

- `NotchoHostKit` gets `fullScreenDisplays(windows:displays:ownPID:)`, tested 100 %. Cases: exact cover, a window one point smaller, a zoomed window, a Window Server window, our own panel, layer ≠ 0, several displays, displays with negative origins.
- Spec §8.3 changes from "full-screen app frontmost" to "a full-screen app shows on the notch's display", and §15.4 names the method and the default.
- Not tested: the "Displays have separate Spaces" setting turned off, and a built-in notched display (none was attached). Both go on the manual QA checklist.
