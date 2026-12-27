# 0026. The Linux host is gtk4-rs, on layer-shell where it exists and X11 elsewhere

- **Status:** Proposed. It becomes Accepted when the prototype below passes on real hardware.
- **Date:** 2026-12-25
- **Ticket:** NOT-441 (T-2201)

## Context

notcho 1.2 adds a Linux host: a floating island at the top centre of each output. Spec §2 names GTK 4, Wayland layer-shell and X11. It must not change the plugin API, the protocol or the package format (§2, §21). The Windows host is Rust and links the core directly, with its decisions in the shared `notcho-hostkit` crate ([ADR 0025](0025-windows-host-in-rust-on-windows-rs.md), NOT-431). The ticket names gtk4-rs, linking `notcho-core` directly, as the default to test.

The ticket asks the spike to prove five things:

- an island at the top centre of each output on GNOME, KDE and wlroots, with a decided fallback for GNOME, which has no layer-shell;
- input regions for click-through;
- fractional scaling;
- on X11, an override-redirect window with a shaped input region;
- idle CPU, measured.

This spike was done from a Mac, so nothing here has run on Linux yet. The decision rests on current documentation and release news, read on 2026-12-25:

- **Crate versions (crates.io).**
  - `gtk4` 0.11.5 (2026-09-20);
  - `gtk4-layer-shell` 0.9.0 (2026-11-21), over the C library 1.x, 1.3.0 in Arch and Homebrew;
  - `x11rb` 0.14.0;
  - `accesskit` 0.25.2.
- **gtk4-layer-shell** works on wlroots compositors (Sway), Smithay ones (COSMIC), Mir ones and KDE Plasma. "Gnome-on-Wayland" and "any X11 desktop" are unsupported. libwayland must be linked after gtk4-layer-shell ([gtk4-layer-shell](https://github.com/wmww/gtk4-layer-shell), [docs.rs](https://docs.rs/gtk4-layer-shell/latest/gtk4_layer_shell/)).
- **GNOME has no layer-shell.** No Mutter support appeared in 2026. A gala discussion says Mutter doesn't expose enough for one outside it. A KDE thread expects GNOME to want a Shell extension instead ([gtk4-layer-shell](https://github.com/wmww/gtk4-layer-shell), [elementary/gala#1705](https://www.github.com/elementary/gala/pull/1705), [discuss.kde.org](https://discuss.kde.org/t/how-do-i-write-a-dock-app-which-works-on-wayland/44641)).
- **GNOME 50 (March 2026) removed the X11 session.** X11 apps still run through Xwayland ([The Register](https://www.theregister.com/2026/03/19/gnome_50/), [Linuxiac](https://linuxiac.com/gnome-50-ends-the-x11-era-after-decades/), [Fedora: Wayland-only GNOME](https://fedoraproject.org/wiki/Changes/WaylandOnlyGNOME)).
- **Xwayland under fractional scaling** is blurry unless Mutter's experimental `xwayland-native-scaling` is on ([GNOME Discourse](https://discourse.gnome.org/t/full-explanation-of-current-hidpi-fractional-and-integer-scaling-support-in-wayland/14225), [Phoronix](https://phoronix.com/news/GNOME-XWayland-Frac-Scaling)).
- **GTK's X11 backend.** It was deprecated in GTK 4.17.4 (February 2025) for removal in GTK 5, and it gets no new features ([GTK blog](https://blog.gtk.org/2025/02/01/whats-new-in-gtk-winter-2025-edition/), [Phoronix](https://phoronix.com/news/GTK-X11-Now-Deprecated)). Every `GdkX11Surface` method, `get_xid` included, has been deprecated since 4.18 ([GdkX11Surface](https://docs.gtk.org/gdk4-x11/class.X11Surface.html)).
- **Input regions and scale in GDK.** `gdk_surface_set_input_region` sets where a surface is clickable; `gdk_display_supports_input_shapes` says whether a backend can ([docs.gtk.org](https://docs.gtk.org/gdk4/method.Surface.set_input_region.html)). `GdkMonitor:scale`, fractional, exists since GTK 4.14 ([docs.gtk.org](https://docs.gtk.org/gdk4/property.Monitor.scale.html)).
- **Global hotkeys.** The GlobalShortcuts portal is implemented by KDE and Hyprland. GNOME's support is unclear. `xdg-desktop-portal-wlr` lacks it ([Arch wiki](https://wiki.archlinux.org/title/XDG_Desktop_Portal), [xdg-desktop-portal-gnome#85](https://gitlab.gnome.org/GNOME/xdg-desktop-portal-gnome/-/issues/85)).
- **Appearance.** The Settings portal carries `org.freedesktop.appearance` `contrast` ([Settings portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Settings.html)), and `reduced-motion` since xdg-desktop-portal 1.21 ([Phoronix](https://phoronix.com/news/xdg-desktop-portal-1.21)).

## Decision

We will write the Linux host in Rust on gtk4-rs, in `hosts/linux`, a workspace crate (`notcho-linux`) whose native code builds only for `cfg(target_os = "linux")`. It needs GTK 4.14 or newer, for fractional monitor scale. Its decisions are in `notcho-hostkit` or in a pure module of its own, covered at 100 %.

### One window per output, two backends

- **Wayland with layer-shell (KDE Plasma, wlroots, Smithay, Mir).** Each output gets a layer surface (`gtk4-layer-shell`).
- **Everything else** gets an X11 window, through Xwayland when the session is Wayland. That covers GNOME, every X11 session (Xfce, Cinnamon, MATE, i3) and any compositor without layer-shell.

Before GTK starts, the host asks the Wayland registry for `zwlr_layer_shell_v1` (`wayland-client`, one round trip). Without it, or without `WAYLAND_DISPLAY`, it calls `gdk::set_allowed_backends("x11")`. So there is one rule, a protocol present or not, and no list of desktops to keep up to date.

**The GNOME fallback is Xwayland, not a Shell extension.** The X11 path is needed anyway for X11 sessions, so GNOME costs no third code path. The cost is that GNOME draws the island through Xwayland: blurry under fractional scaling until `xwayland-native-scaling` is on by default, and dependent on GTK's deprecated X11 backend until GTK 5. A Shell extension stays an option for later. It would be JavaScript outside our tests and coverage, installed by the user from extensions.gnome.org, and rewritten for each GNOME release.

### Reaching the core

As on Windows: the host depends on `notcho-ffi` as an rlib, builds the same `notcho_ffi::Core` with the same composition root, and implements the port traits in Rust. Frames arrive as the §14.2 JSON. Ports run on the core's thread and must not block. Each one hands its frame to GTK's main context (`glib::MainContext::invoke`), where `FrameGate` drops stale frames. There are no generated bindings and no C ABI.

### Plan per requirement

| Requirement                                           | API                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | Risk                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| ----------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Island at the top centre of each output: KDE, wlroots | Outputs come from `gdk::Display::monitors()` (a list model; `items-changed` re-runs the layout). Each gets a window with `LayerShell`: `init_layer_shell`, `set_monitor`, anchored top, left and right, exclusive zone -1 (at the output's top edge, over a top panel; amended below, NOT-519), a strip as tall as macOS's (§15.2). The core places the island in it (§15.3). Keyboard mode `None`, switched to `OnDemand` while the panel holds focus (§15.2; amended below, NOT-525). Layer `Top`, or `Overlay` while "hide in full screen" is off. | **Low to medium.** Well-trodden by bars and docks. Compositors differ on whether a full-screen window covers the `Top` layer. That is how we hide in full screen here (see below), so check each one.                                                                                                                                                                                                                                                                                                                |
| Island on GNOME (no layer-shell)                      | The X11 path below, through Xwayland.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | **High.** Does Mutter keep an override-redirect Xwayland window above Wayland windows, full-screen ones included? Is its position right on every output, mixed scales included? Is it blurry under fractional scaling? An Xwayland window also sees no Wayland pointer outside itself, but it doesn't need to (input regions, below).                                                                                                                                                                                |
| Input regions for click-through                       | `gdk::Surface::set_input_region` with a `cairo::Region` of the shape the notch is moving to (`notcho-hostkit`'s `ClickThrough`, the shape rasterized to spans of pixel rows). It is set on every shape change. On Wayland it is `wl_surface.set_input_region`; on X11, an XShape input region. Hover and clicks come from GTK controllers on the window (`EventControllerMotion`, `GestureClick`), so outside the region the compositor delivers input to what is underneath.                                                                         | **Medium.** Unlike macOS (ADR 0002), the host can't see the pointer outside its own surfaces on Wayland, so the region is the only click-through mechanism. During a spring it lags the drawn shape by up to a frame. Check that clicks at the edge of a growing shape land where the user sees it.                                                                                                                                                                                                                  |
| Fractional scaling                                    | GTK handles `wp-fractional-scale-v1` itself. Each output's scale is `GdkMonitor::scale()` (GTK 4.14), sent in `displaysChanged`. Display-local points are GTK's logical pixels, so the island's geometry needs no conversion on Wayland.                                                                                                                                                                                                                                                                                                              | **Medium.** On X11 sessions GTK scales by whole numbers only (`GDK_SCALE`), with `Xft.dpi` for text. On GNOME's Xwayland it depends on `xwayland-native-scaling` (above). Rasterizing the input region at fractional scales must round outward.                                                                                                                                                                                                                                                                      |
| X11: override-redirect with a shaped input region     | One undecorated window per output (outputs and work areas from RandR through `x11rb`). Before the window maps, the host sets `override_redirect` on its XID with `x11rb` (`ChangeWindowAttributes`, in the `realize` handler), then places it itself (`ConfigureWindow`). The input shape is `set_input_region` above. It is raised again (`ConfigureWindow` with `StackMode::Above`) whenever `_NET_ACTIVE_WINDOW` changes. Unmanaged windows get no taskbar or pager entry.                                                                         | **High.**<br>(1) GTK 4 has no override-redirect API, and its X11 surface API is deprecated, so the hook sits under GTK's feet.<br>(2) The window manager never gives an unmanaged window focus: the host takes it with `SetInputFocus` while the panel is focused, and gives it back on collapse.<br>(3) Full-screen windows may be stacked above it by some window managers. If (1) proves fragile, fall back to a managed `_NET_WM_WINDOW_TYPE_DOCK` window with `_NET_WM_STATE_ABOVE` and `_NET_WM_STATE_STICKY`. |
| Idle CPU                                              | Measure with no plugins and with Focus loaded, on Wayland and on X11. The frame clock's tick callback is added only while a spring runs, so an idle host has no timers.                                                                                                                                                                                                                                                                                                                                                                               | **Low.** §20's budgets: < 0.5 %, ≈ 0 with no timer.                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |

The rest of a host's job ("How to add a host", step 3):

- **Spring:** a tick callback on the frame clock (`gtk::Widget::add_tick_callback`) steps `notcho-hostkit`'s spring, the same one the Windows host steps (ADR 0025), and redraws the shape. NOT-443 draws it with cairo in a `gtk::DrawingArea`; the renderer may move it to `gtk::Snapshot` paths. GTK paces the clock to each output's refresh, 120 Hz included. Reduce Motion gives the 150 ms cross-fade.
- **Drawing the trees:** GTK widgets, one per component:
  - `Text` → `gtk::Label`;
  - `Button` → `gtk::Button`;
  - `TextField` → `gtk::Text`;
  - `ProgressBar` → `gtk::ProgressBar`;
  - `Image` → `gtk::Picture`;
  - stacks → a custom `LayoutManager` that places children by `notcho-hostkit`'s `StackPlan` (§10.6), so the layout matches the render corpus.
  - Icons map through a Linux column (freedesktop icon names) in the generated icon map.
  - So accessibility (AT-SPI), IME and text editing come from GTK. AccessKit isn't needed on Linux.
- **Full screen:** where the island is a layer surface, the compositor hides a `Top` surface under a full-screen window. "Hide in full screen" picks `Top` (on) or `Overlay` (off), and no `fullScreenChanged` is sent, because Wayland gives a client no way to see other windows. On X11, the host sends `fullScreenChanged` per output with `notcho-hostkit`'s `FullScreen` rule (ADR 0003). Its input is the active window's geometry (the covering rule, not `_NET_WM_STATE_FULLSCREEN`), read again on `PropertyNotify` of `_NET_ACTIVE_WINDOW` and when that window moves or resizes.
- **Hotkey:**
  - Wayland: the GlobalShortcuts portal, called through gio's D-Bus (no `ashpd`), which asks the user to confirm and can't report a conflict before binding. It is used on any Wayland session (`WAYLAND_DISPLAY`), GNOME's Xwayland fallback included, since Xwayland's grabs see only the keys sent to X11 windows. A declined binding is reported;
  - X11: `XGrabKey` on the root window, with and without Caps Lock and Num Lock, a `BadAccess` error being the conflict.
  - The hotkey opens on the display the pointer is on (X11), or the one last hovered (Wayland, which shows a client no pointer outside its surfaces). A conflict is sent as a notice.
  - _Risk: medium._ Where neither works (wlroots without a Hyprland portal, possibly GNOME), the hotkey is reported unavailable in a notice; Settings on Linux should show it so.
- **System events:**
  - sleep and wake: logind's `PrepareForSleep`;
  - lock and unlock: the session's `Lock` and `Unlock` signals and `LockedHint` (logind);
  - clock: a `timerfd` with `TFD_TIMER_CANCEL_ON_SET` (`rustix`), and timedated's `Timezone` changing;
  - appearance: the Settings portal's `org.freedesktop.appearance` `contrast` and `reduced-motion`, with `GtkSettings:gtk-enable-animations` as the fallback for Reduce Motion; the locale (`LC_ALL`, `LC_TIME`, `LANG`), the languages (`LANGUAGE`, else the messages locale) and their direction (`notcho-hostkit`'s rule) from the environment;
  - each forwarded at once, as `SystemMonitor` does on macOS; a lock heard from both the signals and `LockedHint` is sent once.
- **Focus:** keyboard mode `None`, `OnDemand` while the core says the panel is focused (amended below, NOT-525) (`SetInputFocus` on X11). The window losing focus is `focus(false)`, which collapses a focused panel: Wayland shows a client no click outside its surfaces, so that is how a click elsewhere closes it.
- **Ports:**
  - clipboard: `gdk::Clipboard`;
  - URLs: `gtk::UriLauncher`, after `OpenableURL`;
  - notifications: `org.freedesktop.Notifications` over D-Bus, not `gio::Notification`, which needs a registered `GApplication` and the installed `.desktop` file's application id;
  - the permission prompt: a GTK window from `notcho-hostkit`'s `PermissionSheet`.
- **Monitors:** the windows are made again when `GdkDisplay`'s monitor list changes or a monitor's geometry or scale does, and `displaysChanged` is sent when the reported displays changed.
- **Hide from screen sharing:** Wayland and X11 have no per-window exclusion, so the setting is hidden on Linux.

### What the prototype must prove on real hardware

Use GNOME 50, KDE Plasma 6 and Sway, each on Wayland, plus one X11 session (Xfce or KDE on X11). Use two outputs: one at 100 % and one at 150 % or 175 %, one of them at 120 Hz.

1. One island per output, centred at the top, below any top panel. It follows outputs being added, removed and rescaled. It is crisp on KDE and Sway at fractional scale. On GNOME, record how blurry it is with and without `xwayland-native-scaling`.
2. It stays above normal and maximized windows on all four. Note what each does with a full-screen window under each layer.
3. Clicks outside the shape reach the window underneath, and clicks inside reach the island, including the flick-and-click run of ADR 0002, on each desktop.
4. No taskbar, dock or Alt-Tab entry anywhere.
5. The springs drop no frames at 120 Hz on KDE and Sway (`GSK_DEBUG=fps` or the compositor's own tools).
6. A click into a `TextField` and the hotkey (where it exists) both take the keyboard. An IME (IBus) composes. Orca reads the island's tree.
7. Idle CPU with no plugins and with Focus loaded, on Wayland and on X11: under 0.5 %. Also record the release binary size and the resident memory.
8. The link order: a release binary with gtk4-layer-shell before libwayland-client, checked with `ldd` and by running it.

### What moves into `notcho-hostkit`

Everything ADR 0025 lists, which both hosts use:

- geometry and shape;
- `ClickThrough`, here deciding the input region's shape rather than a flag;
- the spring;
- `FrameGate`, `StateFrame` and the render-tree model;
- `StackPlan`;
- accessibility and focus order;
- `DateText`;
- displays, full screen, the system monitor, key focus, hotkeys and URL checks.

One addition for Linux: **rasterizing the shape into pixel-row spans at a scale**, rounding outward, for the input region. It is pure, and Windows can use it for the `SetWindowRgn` fallback.

## Alternatives considered

- **A GNOME Shell extension that places and raises a normal Wayland window.** It would be crisp on GNOME. But it is a second language outside our tests, a user install, and breakage with every GNOME release. It is kept as a later option if Xwayland proves too blurry.
- **Only X11/Xwayland everywhere.** One path, but blurry under fractional scaling wherever Xwayland is, and it gives up layer-shell's correct stacking on KDE and wlroots. Layer-shell is also the future, while GTK's X11 backend is not.
- **Only layer-shell, with no island on GNOME.** GNOME is the most common Linux desktop, so that isn't acceptable.
- **The Windows host's approach: custom drawing with AccessKit, through winit or smithay-client-toolkit.** It would share a renderer with Windows. But it would lose GTK's native controls, IME and AT-SPI, which are why the spec names GTK. winit also has no layer-shell. Spec §5.2 asks hosts to draw with native components.
- **Qt 6 with layer-shell-qt.** It is KDE's own route and well supported there. But it is C++, the Rust bindings are immature, and it brings a second toolkit choice where the spec names GTK.
- **A WebView renderer, sharing the simulator's.** It isn't native, has a large memory footprint against §20's 60 MB, and still needs all of the windowing above.

## Consequences

- No protocol, plugin API or package format change (§2, §21).
- `hosts/linux` joins the workspace. CI builds it on the Linux runner with GTK 4.14+ and gtk4-layer-shell installed. Its pure modules count toward 100 % coverage. The GTK and X11 adapters are humble (§3.3) and listed in `coverage-allowlist.md`.
- Spec §2 says which desktops get layer-shell and which get X11. "Hide from screen sharing" is not offered on Linux. On Wayland, the hotkey depends on the GlobalShortcuts portal.
- NOT-431 gains the span rasterizer.
- New tickets follow the prototype, one per row and bullet above.
- Open until the prototype runs:
  - GNOME stacking and blur through Xwayland;
  - override-redirect under GTK 4;
  - keyboard focus for an unmanaged window;
  - the link order: checked against the docs (NOT-443, 2026-12-26), it still needs `ldd` on a release binary. gtk4-layer-shell shims some libwayland-client entry points, so the dynamic linker must load it first ([linking.md](https://github.com/wmww/gtk4-layer-shell/blob/main/linking.md), the crate's README). The app links no libwayland-client of its own: the registry probe's `wayland-client` crate is the pure-Rust backend (no `system` feature), and libwayland-client comes in only as GTK's dependency, after `-lgtk4-layer-shell`;
  - GlobalShortcuts on GNOME.
- Packaging (Flatpak needs both the Wayland and X11 sockets for the two paths) is left to the release work for 1.2.

## Amendment: the native renderer (NOT-445, T-2205)

The Linux host draws the trees as the Windows host does (ADR 0025), from notcho-hostkit's shared steps: `arrange` lays a slot out as the Mac's `NodeView` does, its text measured in Pango, and `paint` lists what to draw. A `gtk::Snapshot` carries the list out into one picture over the notch, with Pango for the text and GSK paths for shapes, so no cairo text binding is needed. Each control is also a native GTK widget where `arrange` put it, so input, focus, IME and AT-SPI stay GTK's. Those widgets are invisible, since the painting draws the controls, except a text field's entry. The entry draws its own text, caret and IME preedit over the painted field, and the painting's text there is left out. While the user interacts, the painting draws the value the control holds (`ControlInput`). The parts a screen reader reads that aren't controls become invisible elements with roles (`elements`). A new run of a plugin starts its controls afresh (`Trees`' `run`).

Icons are Lucide's outlines, the version the simulator uses, bundled in `hosts/linux` and parsed from their SVG elements. That avoids librsvg and an icon theme the desktop may lack. Lucide's ISC licence is already in `THIRD_PARTY_NOTICES` through the simulator.

Corpus snapshots run on CI's Linux runner under Xvfb with GSK's cairo renderer, which needs no GPU. References can only be drawn on Linux. Until `hosts/linux/snapshots/` holds a PNG, the test writes every image to the `linux-snapshot-failures` artifact and passes with a message; reviewed images copied there become the set. From then on, a missing or differing image fails, with 99.5 % of pixels required within 24 of 255 per channel.

Still to come: relative times in the locale's words; following a change of locale, which needs a restart.

## Amendment: the panel's finish (NOT-511, T-2205a)

The notch itself moved into the renderer's picture, drawn with GSK under the trees: its fill, border, and the expanded panel's shadow, a GSK shadow node whose blur radius is the look's (cairo has no blur). The invisible widgets' GTK state flags give each control's look through notcho-hostkit's `Highlight`, which the Windows host's `Controls` also uses: a hovered or pressed `Pressable` dims, and the control focused from the keyboard (GTK's focus-visible; a text field however it got focus) gets the focus ring. A change of those flags draws the island again. The page dots come from notcho-hostkit's `PageDots`; each is also an invisible button the screen reader reads as its page of all. A `List` taller than its box clips its rows and scrolls by the wheel or touchpad (notcho-hostkit's `Scrolls`, one per island's expanded slot); a row out of sight takes no room, so its controls take no clicks. Alerts are announced through GTK 4.14's `gtk_accessible_announce`, from notcho-hostkit's `Alerts`. The Windows host shares these models; its page dots, list scrolling and alert announcement (a UI Automation notification) are not wired yet.

## Amendment: the app shell (NOT-446, T-2206)

GTK 4 has no tray icon, so the menu is a StatusNotifierItem with a dbusmenu, served by gio on the session bus: KDE, most other desktops, and GNOME with the AppIndicator extension show it. GNOME without it shows none (an open gap, below). The menu, Settings' rows, the package checks and the words are notcho-hostkit's `app_menu`, `plugin_settings`, `packages` and `host_text`, which the Windows host shares (ADR 0025); the library's `tray` gives the items dbusmenu ids and `desktop` writes the desktop files. Settings is a plain GTK window rather than libadwaita, which would be a new dependency for one column of rows.

The app registers itself at launch: its desktop entry, which opens `.notchoplugin` files, and their MIME type, under `$XDG_DATA_HOME`, rewritten only when they differ, unless a package installed them (amended below, NOT-447). Launch at login is an XDG autostart entry, which every desktop the host supports reads.

The app is not a `GApplication`, so a second launch, such as opening a package from the file manager while it runs, starts a second app instead of handing the file to the first (amended below, NOT-516). Still to come: single instance (a D-Bus name and an `Open` call), a way into Settings without a tray, the hotkey recorder, display choice and compact width in General, priority order, the developer connection (its listener, and where `notcho dev --app` finds `developer.json` on Linux), the onboarding and the bundled Focus.

## Amendment: on a real desktop (NOT-519, T-2206b)

Running the app on a Raspberry Pi 5 (Debian 13, labwc) found three things.

- **The island is over the top panel.** With exclusive zone 0 the compositor placed the strip below the panel's exclusive zone, so the notch hung under the panel. The Mac's notch is in the menu bar, and the X11 path already places its window at the output's top edge over any panel, so the layer surface now asks for exclusive zone -1: it sits at the top edge whatever other surfaces reserve, and reserves nothing itself. The layer stays as it was (`Top` while "hide in full screen" is on, else `Overlay`). A panel is usually on `Top` too, and compositors stack surfaces of one layer by when they were mapped, so on `Top` the island is over a panel started before it, which is the usual order at login. The strip is transparent and takes the pointer only inside the island, so the panel's ends stay usable; what is under the notch is hidden, as on the Mac.
- **Notices are escaped only for a server that reads markup.** The Desktop Notifications spec makes body markup optional: a server without the `body-markup` capability shows the text as it is, entities included (labwc's showed `can&apos;t`). The app asks `GetCapabilities` once at launch (at most a second, none without an answer) and escapes the body only when `body-markup` is listed (`notice_body`).
- **The tray menu's replies are the types dbusmenu declares.** `glib::Variant`'s `to_variant` boxes a variant inside a tuple or an array, so GetLayout's `(revision, layout).to_variant()` was `(uv)`, which GDBus refused, and the layout's children were boxed twice. The replies are built by one function (`menu_reply`, and `item_property` for the icon's properties), whose tests check each reply's type string against the interface on Linux.

## Amendment: one instance (NOT-516, T-2206a)

The app owns a name on the session bus, `dev.notchonotcho.Instance.<id>` for notcho or a standalone app's bundle id, and serves `Open(aay files)` at `/dev/notchonotcho/Instance`. A later launch asks for the name without queueing; when another app owns it, the launch calls `Open` with its files, made absolute from its own working folder and sent as bytes (a Linux path needn't be UTF-8), and quits before starting a core. notcho installs the files; a launch without any, such as from the desktop's app menu, or any later launch of a standalone app, opens Settings. That is also the way into Settings on a desktop without a tray (GNOME without the AppIndicator extension). The method is served before the name is asked for, so a launch never finds the name without it; calls wait for the main loop, which runs once the app is up. `GApplication` would do the same, but it would take over the app's start-up and main loop, which the shell runs itself; one name and one method are less. Without a session bus, or when the bus refuses the name (an id too long for one), each launch runs on its own, as before.

Still to come: the hotkey recorder (and showing a hotkey that isn't available), display choice and compact width in General, priority order, the developer connection (its listener, and where `notcho dev --app` finds `developer.json` on Linux), the onboarding and the bundled Focus.

## Amendment: packages (NOT-447, T-2207)

- **A .deb and an AppImage, no Flatpak yet.** The .deb covers Debian and Ubuntu, which `apt` installs with what the app links; the AppImage runs on the rest without an install. A Flatpak would run the app in a sandbox it isn't built for: the autostart entry, `~/.config` and the X11 path's window queries all need portals or holes, and the handoff (ADR 0030) needs `--own-name`. It stays open for after 1.2.
- **Built on Debian 13** in a container on the Ubuntu runners: Ubuntu 24.04 has no gtk4-layer-shell, and Debian 13 is the oldest release that has it, so both packages run on Debian 13, Ubuntu 25.04 and later (glibc 2.41).
- **The same files as the app writes.** `notcho_linux::package` makes the desktop entry, the MIME type and the icon from `desktop`'s own functions, with the control file and the Debian `copyright`; `hosts/linux/package.sh` adds the app (in `/usr/lib/notcho`, off `PATH`, where `notcho` is the CLI) and the notices, and builds both. The entry now names an icon, a scalable SVG of the tray's capsule.
- **The app stands aside for a package.** When `applications/notcho.desktop` exists under one of `$XDG_DATA_DIRS`, a package installed the entry, the MIME type and the icon for everyone, so the app writes none and removes its own copies, which would hide them. Run from an AppImage, the entries it writes start the AppImage file (`$APPIMAGE`), not the executable in its temporary mount.
- **LGPL.** GTK 4 and the libraries under it (GLib, Pango, Cairo, gdk-pixbuf, HarfBuzz and others, mostly LGPL 2.1 or later) stay the system's shared libraries in both packages: the .deb depends on them, and the AppImage leaves them out. notcho distributes no copy, and each can be replaced on its own. The `copyright` file in `/usr/share/doc/notcho` says this, beside the licences and `THIRD_PARTY_NOTICES`. The AppImage bundles only gtk4-layer-shell (MIT), linked through `$ORIGIN`, with its copyright file.
- **Signing.** A detached ASCII-armoured GPG signature (`.asc`) for each package, made on a tag when the `LINUX_SIGNING_KEY` secret (with `LINUX_SIGNING_PASSPHRASE`) exists. dpkg and apt don't check a signature inside a lone `.deb`, and an apt repository, whose `Release` file is what apt checks, is later work. An AppImage's embedded signature is left for now: the `.asc` covers it.
- **Updates.** The AppImage embeds `gh-releases-zsync` update information, so AppImageUpdate fetches the newer release's AppImage by its `.zsync` from the latest GitHub Release. The .deb updates when the user installs a newer one, until there is an apt repository. The app's own update prompt is 1.1's auto-update work.
- **Shipping.** Every release run builds and checks both. They join the tag's GitHub Release only when the repository variable `RELEASE_LINUX` is `true`, set once the Linux host ships (1.2) and its QA (NOT-448) passes.

## Amendment: the open notch on a real desktop (NOT-525, T-2205b)

The Raspberry Pi 5 (Debian 13, labwc) found four more things.

- **The keyboard comes at once.** A layer surface switched to `OnDemand` is focused only by the next click on it (wlroots compositors honour on-demand focus through ordinary focus rules), and the switch came after the click that asked for it, so Escape and typing reached nothing. Taking the keyboard now asks for `Exclusive`, which the compositor grants on commit, and switches back to `OnDemand` once the window has it (`is-active`, which GTK sets from the keyboard's enter and leave), so a click elsewhere still takes it away and collapses the panel. A press inside the open panel takes the keyboard too, reported to the core as focus (`Keyboard::clicked`), as a click makes the Mac's panel key; a press on the closed notch stays the core's to decide.
- **The window takes the page dots' clicks.** Each dot's invisible button was made again with every drawing, so a redraw between press and release (the press itself can cause one) dropped the click. The buttons now let the pointer through, and the window's press selects the page of the dot under it (`PageDots::at`); the buttons stay for the screen reader, which presses them.
- **Screen coordinates are (0,0) on purpose.** GTK 4 answers AT-SPI `GetExtents` in screen coordinates with (0,0) and the right size (`gtk_at_spi_translate_coordinates_from_accessible`), since a Wayland client doesn't know where its surfaces are on screen; in window coordinates each element is where it is drawn, since every invisible widget is put at its arranged frame. Assistive technology that needs screen positions (Orca's mouse review, a magnifier following focus) gets them only from the compositor, as for every GTK 4 app on Wayland.
- **Check buttons get an action.** GTK 4.18's AT-SPI `Action` gives `GtkButton`, `GtkSwitch` and a few others built-in actions and every other widget only the actions in its own action group, and a `GtkCheckButton` has none, so assistive technology couldn't toggle the prompt's permissions. Each check button (the prompt's and Settings') gets an action group with `checkbox.toggle`.

The Pi's retest of these found two more.

- **The keyboard is exclusive only until it comes.** A press inside a panel that already had the keyboard asked for `Exclusive` again; `is-active` didn't change, so nothing switched back to `OnDemand`, labwc never took the keyboard away, and a click on the desktop left the panel open. Taking the keyboard now asks for `OnDemand` straight away when the window is active, and otherwise for `Exclusive` until `is-active` comes or 250 ms pass, whichever is first, in case the compositor never reports it for a layer surface. Losing the keyboard is `Keyboard::resigned`, `focus(false)` to the core, which collapses the panel, as the Mac's panel resigning key does. A click on empty desktop that no surface takes still can't reach the app.
- **A dot's button is the dot's box.** GTK's theme gave each dot's invisible button a minimum size of about 36 by 34, so it grew down and right from the dot, and a press at its centre, where assistive technology points, missed the 6-point dot. The button drops the theme's minimum size and padding (`notcho-dot`), so the drawn dot, its button and the window's hit test are all `PageDots::rects`, in the window's coordinates; the button's press is `PageDots::select`, the page `PageDots::at` gives its box.

## Amendment: the app's name and Settings' headings (NOT-523, T-2206c)

AT-SPI names a GTK 4 app by its program name, and one that never sets it, as an app that isn't a `GApplication` doesn't, is "Unnamed", which Orca read out. The app sets its program and application name to `AppMode::name` (notcho, or a standalone app's own name) before GTK starts. Settings' section titles ("General", "Plugins") are labels with the heading role at level 2, so a screen reader can jump between sections.

## Amendment: the onboarding and the bundled Focus (NOT-516, T-2206a)

notcho on Linux onboards and offers Focus as notcho.app does (spec §15.6): while the `onboarded` setting the core reports is off, the first report shows a GTK alert dialog (the host catalog's welcome, Got it, which Escape also chooses); Got it turns the setting on and offers Focus with `install_bundled(again: false)`, as a report with the setting on does at launch. The decisions are `notcho_hostkit::onboarding::Onboarding`'s, shared with Windows. `hosts/linux/package.sh` packs `examples/focus` with `hosts/pack-focus.sh`, the script the Mac build runs, into `usr/lib/notcho/Plugins/focus.notchoplugin`, beside the executable where `AppMode::bundled_plugin` looks; the AppImage has the same tree. A standalone app still offers its own plugin at once and needs no onboarding.
