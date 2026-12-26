# 0025. The Windows host is Rust on `windows-rs`, linking the core directly

- **Status:** Proposed. It becomes Accepted when the prototype below passes on real hardware.
- **Date:** 2026-12-25
- **Ticket:** NOT-430 (T-2101)

## Context

notcho 1.1 adds a Windows host: a floating island at the top centre of each monitor (spec §2). Adding it must not change the plugin API, the protocol or the package format (§2, §21). A host only reports the world and draws what the frames say (§5.2, §5.3). Its own decisions go in a pure, fully tested library, as `NotchoHostKit` does on macOS ("How to add a host" in `docs/architecture.md`). NOT-431 (T-2102) ports those decisions to a Rust crate, `notcho-hostkit`, that the Windows and Linux hosts share.

The ticket asks the spike to prove six things:

- a borderless, always-on-top island at the top centre of each monitor;
- per-monitor DPI;
- click-through outside the shape;
- no taskbar entry, and hidden from Alt-Tab;
- a 60/120 Hz spring;
- binary size and idle CPU, measured.

This spike was done from a Mac, so nothing here has run on Windows yet. The decision rests on current official documentation, read on 2026-12-25:

- **`windows-rs`.** The `windows` and `windows-sys` crates are at 0.101.0 (crates.io, 2026-11-30). Microsoft documents them as covering "any Windows API (past, present, and future)", Win32 and Composition included ([Rust for Windows](https://learn.microsoft.com/windows/dev-environment/rust/rust-for-windows)). There is no official statement that WinUI 3 (`Microsoft.UI.Xaml`) is supported from Rust. Only community bindings exist, such as `winio-winui3`.
- **Window styles** ([Extended Window Styles](https://learn.microsoft.com/windows/win32/winmsg/extended-window-styles), [The Taskbar](https://learn.microsoft.com/windows/win32/shell/taskbar#about-the-taskbar)):
  - `WS_EX_TOOLWINDOW`: a tool window "does not appear in the taskbar or in the dialog that appears when the user presses ALT+TAB".
  - `WS_EX_NOACTIVATE`: the window doesn't become the foreground window when clicked.
  - `WS_EX_TOPMOST`: the window stays above every window that isn't topmost.
  - `WS_EX_NOREDIRECTIONBITMAP`: the window has no redirection surface, for content drawn by DirectComposition.
- **Layered windows and click-through.** "If the layered window has the `WS_EX_TRANSPARENT` extended window style, the shape of the layered window will be ignored and the mouse events will be passed to other windows underneath" ([Window Features, Layered Windows](https://learn.microsoft.com/windows/win32/winmsg/window-features#window-types)). A DirectComposition target window "can be a layered window" ([DirectComposition basic concepts](https://learn.microsoft.com/windows/win32/directcomp/basic-concepts#composition-target-window)). `WM_NCHITTEST` returning `HTTRANSPARENT` only passes input to windows of the same thread ([Mouse Input Overview](https://learn.microsoft.com/windows/win32/inputdev/about-mouse-input#mouse-messages)), so it can't make the island click-through.
- **Watching the pointer everywhere.** A `WH_MOUSE_LL` hook that is too slow "is silently removed", with no way to find out, and Microsoft says most such apps "should monitor raw input instead" ([LowLevelMouseProc](https://learn.microsoft.com/windows/win32/winmsg/lowlevelmouseproc#remarks)).
- **DPI.** In Per Monitor v2 an app sees each display's raw pixels, is never bitmap-scaled, and gets `WM_DPICHANGED` ([High DPI desktop development](https://learn.microsoft.com/windows/win32/hidpi/high-dpi-desktop-application-development-on-windows#dpi-awareness-mode), [DPI_AWARENESS_CONTEXT](https://learn.microsoft.com/windows/win32/hidpi/dpi-awareness-context)). It should be declared in the manifest, not through the API ([SetProcessDpiAwarenessContext](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-setprocessdpiawarenesscontext)).
- **Frame timing.** `DCompositionWaitForCompositorClock` wakes a render thread on each compositor frame, on every monitor and at Dynamic Refresh Rate. `DCompositionBoostCompositorClock` asks for the higher rate. Both need Windows build 22000, that is Windows 11 ([Compositor clock](https://learn.microsoft.com/windows/win32/directcomp/compositor-clock/compositor-clock), [DCompositionWaitForCompositorClock](https://learn.microsoft.com/windows/win32/api/dcomp/nf-dcomp-dcompositionwaitforcompositorclock)).
- **UniFFI for C#.** NordSecurity's `uniffi-bindgen-cs` is at v0.12.1 and targets uniffi-rs 0.32.2 ([its README](https://github.com/NordSecurity/uniffi-bindgen-cs)). The core pins UniFFI `=0.33.0` (ADR 0006).
- **Accessibility.** AccessKit has a Windows adapter that implements UI Automation, with single- and multi-line text input. The same project also has an AT-SPI adapter for Unix ([AccessKit](https://github.com/AccessKit/accesskit); `accesskit` 0.25.2 and `accesskit_windows` 0.35.3 on crates.io).

## Decision

We will write the Windows host in Rust, as option (a) of the ticket:

- **Calls:** Win32 and DirectComposition through `windows-rs`.
- **Drawing:** Direct2D and DirectWrite.
- **Accessibility:** UI Automation through AccessKit.
- **Decisions:** `notcho-hostkit`.

It lives in `hosts/windows` as a workspace crate (`notcho-windows`). Its native code builds only for `cfg(windows)`. Everything in it that decides is in `notcho-hostkit` or in a pure module of its own, covered at 100 % on any OS. The minimum OS is Windows 11 (build 22000), for the compositor clock. Windows 10 support ended in October 2025.

### Reaching the core

The host links the core in process as an ordinary Rust dependency. It doesn't use a C ABI or generated bindings:

- It depends on `notcho-ffi` as an rlib, which is already one of its crate types. It builds the same `notcho_ffi::Core` the Mac app builds, with the same composition root (core, sandbox, network, devserver). It implements the port traits (`Presenter`, `ClipboardPort`, `UrlOpener`, `PermissionPrompter`, `Notifier`, `LogPort`, `SettingsObserver`, `PluginsObserver`) as Rust trait objects.
- Events go in and frames come out as the same §14.2 JSON the Swift host and the simulator read, through the same checks. So no new wire is added and the parity corpora apply unchanged.
- The UniFFI scaffolding is compiled in but never called. If it ever gets in the way, the composition root moves out of `notcho-ffi` into a crate both use. That is a refactor, not a design change.
- Port calls run on the core's thread and must not block (ADR 0006). Each port posts the frame to the UI thread with `PostMessageW` to the first island window, and the UI thread runs it through `FrameGate`, as `FrameSequencer` does on macOS.

### Plan per requirement

| Requirement                                                         | API                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             | Risk                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Island at the top centre of each monitor, borderless, always on top | One `WS_POPUP` window per monitor the core sends frames for. Extended styles: `WS_EX_TOPMOST \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_LAYERED \| WS_EX_NOREDIRECTIONBITMAP`. Each covers a strip across the top of its monitor, as on macOS (§15.2). Monitors come from `EnumDisplayMonitors` and `GetMonitorInfoW`: `rcMonitor` gives the bounds; `rcWork` gives the top inset of a taskbar docked at the top, reported as the menu bar height. `WM_DISPLAYCHANGE` and `WM_SETTINGCHANGE` (`SPI_SETWORKAREA`) re-run the layout. The core already places the island (§15.3, "No notch").                                                                                                                                                                                               | **Medium.** Topmost windows are ordered among themselves. Shell surfaces (Start, the notification centre, taskbar flyouts) can still cover the island. The host re-asserts `HWND_TOPMOST` when the foreground window changes (`SetWinEventHook(EVENT_SYSTEM_FOREGROUND)`). Show desktop (Win+D) must leave it alone. Both need hardware.                                                                                    |
| Per-monitor DPI                                                     | Per Monitor v2 is set with `SetProcessDpiAwarenessContext` before any window (NOT-432: the app has no manifest yet). Each monitor's scale is `GetDpiForMonitor / 96`. Bounds are converted to display-local points with the origin top left (§6.1) in `notcho-hostkit`. `WM_DPICHANGED` re-runs the layout and resizes the Direct2D surfaces.                                                                                                                                                                                                                                                                                                                                                                                                                                                   | **Low.** Desktop coordinates are physical pixels, and monitors at different scales don't form one continuous space of points. The core works per display, display-local, so nothing needs one. The pointer's monitor comes from the physical point, half-open, as `Mouse` does on macOS.                                                                                                                                    |
| Click-through outside the shape                                     | Each window ignores the mouse by default (`WS_EX_TRANSPARENT` set). The pointer comes from Raw Input registered with `RIDEV_INPUTSINK`, read with `GetCursorPos` on each `WM_INPUT`. `notcho-hostkit`'s `ClickThrough` decides from the pointer and the shape the notch is moving to. The adapter flips `WS_EX_TRANSPARENT` only when the answer changes. This is the global-monitor design of ADR 0002.                                                                                                                                                                                                                                                                                                                                                                                        | **High, and the first thing to prove.** (1) Layered windows with DirectComposition content and a toggled `WS_EX_TRANSPARENT` may not pass clicks as documented for redirected layered windows. (2) The fast move-and-click case: ADR 0002 lost a few clicks at a 15 ms dwell. Fallback: `SetWindowRgn` to the shape on every shape change. Its region also clips drawing, so the expanded shadow would need its own window. |
| No taskbar entry, hidden from Alt-Tab                               | `WS_EX_TOOLWINDOW` with no owner and no `WS_EX_APPWINDOW`. The menu-bar item becomes a notification-area icon (`Shell_NotifyIconW`).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | **Low.** Documented behaviour. Check Task View (Win+Tab) too.                                                                                                                                                                                                                                                                                                                                                               |
| Spring at 60/120 Hz                                                 | While a notch moves, the UI thread's loop waits on `DCompositionWaitForCompositorClock` between steps, and on the next message otherwise (NOT-433 chose this over a render thread: the frames, the pointer and the drawing stay on one thread). The boost (`DCompositionBoostCompositorClock`) isn't asked for yet; the prototype's frame-drop check decides. Each frame steps the core's spring in `notcho-hostkit`: SwiftUI's `spring(response:dampingFraction:)` as a damped oscillator with ω₀ = 2π / response and ζ = the damping fraction, retargeted mid-flight keeping position and velocity (§15.5). The shape path is redrawn with Direct2D into an `IDCompositionSurface`, then `Commit`. Under Reduce Motion it is the 150 ms cross-fade (`IDCompositionDevice` opacity animation). | **Medium.** CPU and GPU cost of redrawing the path each frame at 120 Hz. If it's too high, draw the body once and animate a clip and transforms. The compositor clock doesn't exist before Windows 11, hence the minimum OS. The spring must match SwiftUI's to the pixel on the render corpus, so `notcho-hostkit` tests the curve against values sampled from SwiftUI.                                                    |
| Binary size and idle CPU                                            | Measure a release build (`trim-paths`, stripped) and the CPU of an idle process with no plugins and with Focus loaded.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | **Low.** Budgets are §20's: idle CPU < 0.5 %, ≈ 0 with no timer. Raw Input wakes the UI thread on every pointer move anywhere, so measure it while the mouse moves too.                                                                                                                                                                                                                                                     |

The rest of a host's job ("How to add a host", step 3), with the API each uses:

- **Keys and focus:** the window activates on a click inside the shape, and when the hotkey or a focused `TextField` asks (`SetForegroundWindow`). The process that gets `WM_HOTKEY` may take the foreground. Esc and the arrows go to the core as `Key` events. Collapsing gives focus back to the previous foreground window. As built (NOT-502): `notcho-hostkit`'s `Keyboard` decides, as on Linux. When it takes the keyboard for a panel, the window loses `WS_EX_NOACTIVATE` and gets `SetForegroundWindow` and `SetFocus`, remembering the foreground window unless it is an island's. On collapse it gets `WS_EX_NOACTIVATE` back, and the remembered window gets the keyboard back only if the island still has it. `WM_KEYDOWN` gives Escape, Return, Tab, the arrows and F1–F24, and `WM_CHAR` the characters typed, a surrogate pair as one, without control or private-use ones (the crate's `keys`). `Keyboard` routes each: Escape always to the core, Tab stays in the panel, and a focused text field keeps the rest. `WM_ACTIVATE` with `WA_INACTIVE` is the system taking the keyboard, sent once as `focus(false)`. _Risk: medium._ Foreground rules may refuse activation in other cases; prove it on hardware.
- **Hotkey:** `RegisterHotKey` on the first island window, with `MOD_NOREPEAT`, whenever the settings report changes the `hotkey` setting (the crate's `Hotkey`: control, option, shift and command as `MOD_CONTROL`, `MOD_ALT`, `MOD_SHIFT` and `MOD_WIN`; a letter or digit as its own virtual key, F1–F20 as `VK_F1`…). A conflict is a registration that fails, shown as a warning notice: `ERROR_HOTKEY_ALREADY_REGISTERED` says Windows or another app has it. That catches more than macOS can, which only sees its own registrations and the system's shortcuts. A hotkey of Ctrl and Alt without Win that types a character on the keyboard layout (`ToUnicodeEx` with those keys held: Ctrl+Alt is AltGr on many European layouts) isn't registered, with a warning notice, so the user can still type it (NOT-503). `WM_HOTKEY` sends `hotkey` with the display the pointer is on.
- **Full screen:** the window-bounds rule of ADR 0003, decided by `notcho-hostkit`'s `FullScreen`. The input is the foreground window and its monitor (`GetForegroundWindow`, `MonitorFromWindow`, `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)`), checked again on `EVENT_SYSTEM_FOREGROUND` and `EVENT_OBJECT_LOCATIONCHANGE` of that window. There is no polling.
- **System events:**
  - sleep and wake: `WM_POWERBROADCAST` (`PBT_APMSUSPEND`, `PBT_APMRESUMEAUTOMATIC`);
  - lock and unlock: `WTSRegisterSessionNotification` (`WTS_SESSION_LOCK`, `WTS_SESSION_UNLOCK`);
  - clock: `WM_TIMECHANGE`;
  - displays: `WM_DISPLAYCHANGE`, `WM_DPICHANGED` and `WM_SETTINGCHANGE` (`SPI_SETWORKAREA`) read the monitors again; `notcho-hostkit`'s `DisplaysWatch` sends `displaysChanged` only when what the core is told changed (never with no monitor), and then the windows are placed again (one per monitor, the first kept) and `Panels::set_monitors` forgets a display that went;
  - appearance: `SPI_GETCLIENTAREAANIMATION` off for Reduce Motion (so the core asks for `crossFade`), `SPI_GETHIGHCONTRAST` for Increase Contrast, `GetUserDefaultLocaleName` for the locale, `GetUserPreferredUILanguages` for the languages, and `AppsUseLightTheme` for light or dark. Right to left is the renderer's rule on the first preferred language, as on macOS, not `LOCALE_IREADINGLAYOUT`, so the core and the trees agree. It is read at launch and on `WM_SETTINGCHANGE` for those settings, `intl` and `ImmersiveColorSet`, and sent when it changed;
  - every top-level window gets these broadcasts, so the crate's `change` decides what each message means and counts only the first island window's sleep, wake, lock, unlock and clock.
- **Drawing the trees:** one Direct2D/DirectWrite renderer per component. Layout comes from `notcho-hostkit` (`StackPlan`, §10.6). Icons map to Segoe Fluent Icons through a table in the Windows crate (amended below).
- **`TextField`:**
  - a single-line editor on DirectWrite hit testing;
  - IME composition through IMM32 (`WM_IME_STARTCOMPOSITION`, `ImmSetCompositionWindow`);
  - exposed to UI Automation as an AccessKit text input.
  - _Risk: high._ It is the one control Windows doesn't give us for free. Prove a Japanese IME and Narrator on it.
  - As built (NOT-510): a click in the field, Tab or Narrator gives it the keyboard (`Keyboard::text_field`); typed characters are added at its end, Backspace takes the last off, Return submits, all through `ControlInput`. There is no caret, selection or IME composition yet (NOT-510's follow-up).
- **Accessibility:** AccessKit's UI Automation adapter. The tree and focus order come from `notcho-hostkit`'s accessibility model.
- **Input on the controls (as built, NOT-510):** the island window's own mouse messages (`WM_MOUSEMOVE`, `WM_LBUTTONDOWN` and `WM_LBUTTONUP` with the pointer captured, `WM_MOUSELEAVE` through `TrackMouseEvent`) go to `notcho-hostkit`'s `interact::Controls`, as display-local points. It finds the innermost control under the pointer and lands a press only on the control it began on. It drags a slider to the value under the pointer (snapped to its step, mirrored right to left) on `ControlInput`'s throttle, a timer per flush. It flips a toggle, highlights a hovered or pressed `Pressable` at 0.8 or 0.6 opacity, and draws a 2 pt accent ring around the control with the keyboard focus, which Tab and Shift-Tab move in tree order. Space presses the focused control. The tree drawn and told to Narrator is the plugin's with the held values, the highlight and the ring. A `Menu` opens a native popup (`TrackPopupMenuEx`, items greyed while disabled), shown outside the app's state because it runs a modal loop; the chosen item sends `onSelect`. Narrator's actions (click, focus, set value, increment, decrement) come from UI Automation's threads, are posted to the island window, and become the same requests. The AccessKit tree is built from `notcho-hostkit`'s `elements::all_elements`, the elements model the Linux host reads, plus the controls and lists. A `List` doesn't scroll yet.
- **Ports:**
  - clipboard: `OpenClipboard`, `SetClipboardData(CF_UNICODETEXT)`;
  - URLs: `ShellExecuteW` on an `https`/`mailto` URL `notcho-hostkit` already accepted (`urls::openable_url`, as `OpenableURL`);
  - notifications: a notification-area balloon, which Windows shows as a toast, from an icon added with the first notice (NOT-434 chose it over the Windows App SDK's `AppNotificationManager`, which needs the SDK's runtime); each notice is logged too;
  - permission prompt: a modeless topmost window with a checkbox per permission (`notcho-hostkit`'s `prompts`, the Mac's rules), so the notches keep moving; it needs the common controls 6 manifest to look current.
- **Hide from screen sharing:** `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`.

### What the prototype must prove on real hardware

Use Windows 11 24H2 or newer, a 60 Hz monitor at 100 % beside a 120 Hz monitor at 150 % or 175 %, and a top-docked taskbar in one run:

1. One island per monitor, centred at the top, crisp at both scales. It moves correctly when a monitor is unplugged, its scale changes, or the taskbar moves.
2. It is above every normal window, maximized ones included, after Win+D, and with the Start menu open and closed.
3. Clicks outside the shape reach the window underneath, 3 of 3. Clicks inside reach the island, including the flick-and-click run of ADR 0002 (dwell 80 ms and 15 ms). If 2 fails, try the `SetWindowRgn` fallback.
4. No taskbar button, and absent from Alt-Tab and Task View.
5. The open and close springs drop no frames at 120 Hz with the boost (PresentMon or `DCompositionGetStatistics`). Reduce Motion gives the cross-fade.
6. Idle CPU with no plugins and with Focus loaded, still and with the mouse moving: under 0.5 %. Report the release binary size and the working set.
7. A click into a `TextField` and the hotkey both take keyboard focus. A Japanese IME composes in the field. Narrator reads the island's tree.

### What moves into `notcho-hostkit`

NOT-431's list, plus what this host needs that `NotchoHostKit` already decides on macOS:

- display-local conversion from physical pixels and a scale, and finding the monitor under a point (half-open), from `Coordinates`, `Displays` and `Mouse`;
- one window per reported display, and the strip each covers (`NotchPanels`);
- the full-screen rule from window bounds (`FullScreen`);
- which system events to send, and when (`SystemMonitor`);
- key focus (`KeyFocus`) and hotkey validation (`Hotkeys`, with a Windows modifier set);
- URL checks (`OpenableURL`).

One addition: **the spring** (SwiftUI's curve, stepped per frame and retargetable). macOS keeps SwiftUI's own spring. The Windows and Linux hosts step this one, and a corpus of sampled SwiftUI values keeps them equal. The `TextField` editing model (caret, selection, composition) stays in the Windows crate's pure module until the Linux host shows it needs one too; it doesn't, because GTK has its own field.

## Alternatives considered

- **(b) WinUI 3 in C#, with UniFFI C# bindings.** It brings real Fluent controls, UI Automation and text input for free, and Composition springs. We rejected it:
  - The bindings are a third-party generator one UniFFI release behind the pin (0.32.2 against `=0.33.0`). Every UniFFI bump would wait on it.
  - It adds a second app language and the .NET runtime, or NativeAOT, to build, sign and ship.
  - `notcho-hostkit` would need an FFI of its own to reach C#, or a C# port that drifts.
  - A transparent, non-rectangular, click-through WinUI window still needs the same Win32 interop (`AppWindow` plus the `HWND` styles above), so WinUI saves none of the hard part.
- **WinUI 3 or XAML Islands from Rust.** Microsoft doesn't support it; only community bindings generated from the metadata exist.
- **(c) A Rust UI toolkit (Slint, iced, egui, on winit).** We rejected it:
  - Their window abstraction is what we'd have to work around: per-monitor topmost tool windows, toggled click-through, and on Linux, layer-shell, which winit doesn't have.
  - Their layout would sit beside `StackPlan`, two layout engines for one corpus.
  - Their controls don't look native on either platform anyway.
- **`Windows.UI.Composition` (the WinRT Visual layer) instead of DirectComposition.** It is also hostable in Win32 (`ICompositorDesktopInterop`) and has natural-motion springs. But it needs a `DispatcherQueue` on the UI thread, and its spring (period and damping ratio, run by the compositor) can't be made to match SwiftUI's curve and retargeting exactly. We step the spring ourselves either way, so DirectComposition is enough.
- **Click-through by per-pixel alpha (`UpdateLayeredWindow`).** Hit testing would follow the drawn alpha for free. But it draws through a CPU bitmap on every frame, which doesn't fit a 120 Hz spring.
- **A low-level mouse hook (`WH_MOUSE_LL`) for the pointer.** Windows removes it silently when it is slow, and Microsoft recommends Raw Input.

## Consequences

- No protocol, plugin API or package format change (§2, §21). The core, `notcho-ffi` and the corpora are unchanged.
- `hosts/windows` joins the workspace. CI builds it on the Windows runner, the only full compile check: `cargo check --target x86_64-pc-windows-msvc` of the workspace doesn't run on Linux or macOS, since a C dependency of the core (`aws-lc-sys`) needs the Windows SDK's headers. Its pure modules count toward 100 % coverage everywhere. The native adapters are humble (§3.3) and listed in `coverage-allowlist.md` with that reason, as the Swift app target is.
- NOT-431 gains the items above, the spring among them.
- New tickets follow the prototype, one per row of the table and per bullet above, each with its tests. They don't exist yet, because the prototype may change them.
- Open until the prototype runs:
  - `WS_EX_TRANSPARENT` on a layered DirectComposition window;
  - topmost against shell surfaces;
  - foreground activation on the hotkey;
  - the `TextField` IME.
- Spec §2 and `docs/architecture.md` record the stack.

## Amendment: the renderer (NOT-436, T-2107)

- **Layout and look in `notcho-hostkit`.** `arrange` places every node as the Mac's `NodeView` does (padding, `minWidth`/`maxWidth`, filling a stack, `width`/`height`, then the component, each stack over `StackPlan`), measuring text through a `Measure` port; `paint` turns the arranged tree into platform-neutral steps (fills, strokes, text, icons, images, paths, arcs, and layers for opacity, rounded clips and the shimmer), which Direct2D here and cairo on Linux carry out. The colour names take the simulator's dark values (`palette`), the notch's background animates with the shape's spring, and `Trees`, `ImageStore` (the core's 24 MiB, least recently used first) and the Sparkline's geometry and summary are shared too. The controls are drawn by `paint`, not by the system: a Fluent-like look of our own, the same on Windows and Linux.
- **Icons** are a table in the Windows crate (`icons.rs`), not a column of the generated `icons.json`: only this host reads it, and it compiles in; 20 of the 125 have no Segoe Fluent glyph and take the closest one.
- **Text formatting** uses the ICU that Windows ships (`icu.dll`, Windows 10 1903 and later) through `windows-sys`, in the appearance's locale.
- **UI Automation** goes through AccessKit's adapter, as decided; its actions do nothing until the island's controls take input.
- **Snapshots.** `hosts/windows/tests/render_snapshots.rs` draws the corpus on WARP into PNGs, one reference set per Windows build (`tests/snapshots/windows-<build>/`), as ADR 0015 does per macOS version. References can be recorded only on Windows, so a build with no set at all only warns and uploads what it drew (`windows-snapshots`); review it and commit it. Once a set exists, a missing or different image fails the gates job, which uploads the images it drew.
