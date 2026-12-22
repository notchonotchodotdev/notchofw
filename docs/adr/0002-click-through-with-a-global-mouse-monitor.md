# 0002. Click-through and hover with a global mouse monitor

- **Status:** Accepted
- **Date:** 2026-12-22
- **Ticket:** NOT-7 (S-1)

## Context

The notch is a SwiftUI shape inside a larger borderless, non-activating `NSPanel` at `.statusBar` level (spec §15.2). The panel covers the largest expanded frame, so most of it is empty. Clicks there must reach the menu bar and the windows underneath, while the shape itself must take hover and clicks, including a fast move-and-click. The app runs in the App Sandbox without Accessibility permission.

Spike S-1 built a throwaway sandboxed app (bundle `dev.notchonotcho.spike.s1`) with a 640 × 260 pt panel holding a 220 × 38 pt shape that grows to 480 × 180 pt on hover. It compared four mechanisms:

| Mode      | How the empty area lets clicks through                                                              | Hover from        |
| --------- | --------------------------------------------------------------------------------------------------- | ----------------- |
| `alpha`   | The window server passes clicks on fully transparent pixels.                                        | Tracking area     |
| `hittest` | `hitTest(_:)` returns `nil` outside the shape.                                                      | Tracking area     |
| `monitor` | Global and local `mouseMoved` monitors set `ignoresMouseEvents` to false only while over the shape. | The same monitors |
| `poll`    | A 120 Hz timer reads `NSEvent.mouseLocation` and sets `ignoresMouseEvents` the same way.            | The same timer    |

Each mode was checked by hand and then by a driver that posts real `CGEvent`s through the HID tap. Each run: hover into the shape, 3 clicks inside, 5 flick-and-clicks (pointer moves away, comes back, clicks), and 3 clicks on a separate app's window placed under the panel but outside the shape. Runs were on macOS 27.2 with two external displays and no built-in display. The flick dwell is the time from arriving on the shape to pressing the button.

| Mode      | Clicks inside (of 8), dwell 80 ms | Clicks inside (of 8), dwell 15 ms, pointer jumps | Clicks reaching the window underneath (of 3) |
| --------- | --------------------------------- | ------------------------------------------------ | -------------------------------------------- |
| `alpha`   | 8 (4 runs)                        | 8                                                | **0** in every run                           |
| `hittest` | 8 (4 runs)                        | 8                                                | **0** in every run (also seen by hand)       |
| `monitor` | 8 (5 runs)                        | 4 to 6                                           | 3 in every clean run                         |
| `poll`    | 8 (5 runs)                        | 4 to 6                                           | 3 in every clean run                         |

With a realistic flick path (the pointer passes through points on its way, 8 ms apart) and a 15 ms dwell, `monitor` caught 23 of 24 clicks over 3 runs. Two early runs showed hover exits while the pointer was still; they did not recur in 12 later runs, and are most likely a real mouse being touched during the automated run.

Other findings:

- A global `mouseMoved` monitor works in the App Sandbox without Accessibility permission.
- A tracking area rebuilt while the pointer is already inside it (the shape just grew) never sends `mouseExited` unless it has `.assumeInside`, so the notch stays open. This no longer matters with the chosen mechanism, but any tracking area the host keeps needs it.
- When displays change (a laptop lid closes, a display is plugged in), the panel keeps its old frame and ends up off-centre or on the wrong screen. The layout has to run again on `NSApplication.didChangeScreenParametersNotification`.
- External displays report `safeAreaInsets.top == 0`, which means no notch.

## Decision

We will make the panel ignore mouse events by default. A global and a local `NSEvent` monitor for `mouseMoved` and `leftMouseDragged` will drive both click-through and hover. On each event, the host passes the pointer location and the current shape of each panel to a pure function in `NotchoHostKit`, which returns whether that panel accepts the pointer and whether the notch is hovered. The adapter sets `ignoresMouseEvents` only when the answer changes.

- The decision uses the shape the notch is moving to, not the frame being animated, and it runs again whenever the shape changes for any other reason (hotkey, API call, size or appearance change), using the last pointer location.
- There is one panel per display in use. The layout runs again on every screen-parameter change.
- No safety margin around the shape: a 16 pt margin showed no measurable gain, and it would block clicks just outside the notch.

## Alternatives considered

- **Transparent pixels (`alpha`)**: rejected. The empty, fully transparent area of the panel still caught every click, so the menu bar and the windows underneath stopped working.
- **Hit-test override (`hittest`)**: rejected. AppKit drops the click, but the window server has already sent it to our window, so nothing underneath receives it.
- **Polling (`poll`)**: works as well as the monitor, but wakes the app 120 times a second even when the pointer is still, which costs energy and works against App Nap. The monitor does work only when the pointer moves.

## Consequences

- `NotchoHostKit` gets a pure click-through and hover decision (pointer, shapes per display → accepts and hovered per panel), tested 100 %. The monitor and panel adapters stay thin and go on the allowlist.
- Known limit: when the pointer jumps onto the shape with no motion in between (synthetic events, a pen tablet in absolute mode) and clicks within about 15 ms, the click can go to the window underneath, because the window server applies `ignoresMouseEvents` asynchronously. Normal mouse and trackpad motion is not affected. The manual QA checklist keeps a fast flick-and-click check.
- Spec §15.2 names this mechanism, and §15.3 already requires a new layout on display changes.
