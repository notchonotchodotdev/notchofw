# Components roadmap

This roadmap lists the components added to the 16 built-in [Components](components.md) for 1.0, and those planned after it. The model behind it is in [ADR 0019](adr/0019-component-model.md):

- **Primitives** are protocol nodes or props. Every host draws them, and they freeze at 1.0.
- **Composed** components are TSX in `@notcho/ui`. They are built from primitives, themed, and can be copied into a project with `notcho add <name>`.

The table uses these columns:

- **Layer**: primitive (P) or composed (C).
- **Pre-1.0**: lands before the protocol freeze (NOT-183, T-2008).
- **Size**: S is under a day, M is 1–3 days, L is more.
- **Ticket**: the OpenBoard implementation ticket.
- **Status**: Done once it shipped, else Planned.

## Building blocks (prerequisites)

| Item                                                                       | Layer | Why the notch needs it                                                             | Inspired by                                               | When    | Size | Ticket  | Status |
| -------------------------------------------------------------------------- | ----- | ---------------------------------------------------------------------------------- | --------------------------------------------------------- | ------- | ---- | ------- | ------ |
| `createContext`, `useContext`, `useReducer`                                | SDK   | Theme and group state (RadioGroup, Tabs) without passing props through every level | React                                                     | Pre-1.0 | M    | T-1110a | Done   |
| Box style props (`background`, `radius`, `borderColor`/`Width`, `opacity`) | P     | Cards, badges, chips, avatars and skeletons can't be drawn today                   | RN `View` style, SwiftUI `.background`/`.clipShape`       | Pre-1.0 | M    | T-1110b | Done   |
| `Pressable`                                                                | P     | Any tappable custom control (chip, segment, row, tab)                              | RN `Pressable`, Flutter `InkWell`                         | Pre-1.0 | M    | T-1110c | Done   |
| `accessibilityRole`, `accessibilityState`, `accessibilityValue`            | P     | VoiceOver must announce a composed checkbox as a checked checkbox                  | RN accessibility props, SwiftUI `.accessibilityAddTraits` | Pre-1.0 | M    | T-1110d | Done   |
| Theme tokens, `ThemeProvider`, `variants()`                                | C     | One look across plugins, with a per-plugin override                                | Flutter `ThemeData`, shadcn variants                      | Pre-1.0 | M    | T-1110e | Done   |
| `notcho add <component>`                                                   | CLI   | Edit a prebuilt component by owning its source                                     | shadcn CLI `add`                                          | Pre-1.0 | M    | T-1110f | Done   |

## Components

| Component                       | Layer | Why it fits a notch                                                                                              | Inspired by                                                | When     | Size | Ticket  | Status  |
| ------------------------------- | ----- | ---------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------- | -------- | ---- | ------- | ------- |
| Badge                           | C     | Unread counts and status beside the notch, in a compact slot                                                     | Flutter `Badge`, shadcn Badge                              | Pre-1.0  | S    | T-1110g | Done    |
| Chip                            | C     | Filters and tags in the panel; can be pressed                                                                    | Flutter `Chip`, Material                                   | Pre-1.0  | S    | T-1110g | Done    |
| Card / Section                  | C     | Groups content in the expanded panel; `Section` adds a header                                                    | Flutter `Card`, SwiftUI `Section`/`GroupBox`               | Pre-1.0  | S    | T-1110g | Done    |
| Avatar                          | C     | Caller, sender or contact; image with an initials fallback                                                       | shadcn Avatar, Flutter `CircleAvatar`                      | Pre-1.0  | S    | T-1110g | Done    |
| Link                            | C     | An inline URL that calls `openUrl` (the permission and the gesture window apply)                                 | SwiftUI `Link`, RN `Linking`                               | Pre-1.0  | S    | T-1110g | Done    |
| Spinner                         | C     | Busy state in a compact slot; an indeterminate `ProgressRing` with a role and label                              | RN `ActivityIndicator`, SwiftUI `ProgressView`             | Pre-1.0  | S    | T-1110g | Done    |
| Countdown                       | C     | Timers and meetings; `DateText` timer with label and tone when near zero, so no re-render                        | SwiftUI `Text(timerInterval:)`                             | Pre-1.0  | S    | T-1110g | Done    |
| InlineAlert / Toast             | C     | A short message in the panel (success, warning, error), with an optional action and auto-dismiss                 | Flutter `SnackBar`, RN `ToastAndroid`, shadcn Alert/Sonner | Pre-1.0  | M    | T-1110g | Done    |
| Skeleton (static)               | C     | A placeholder while data loads; shimmer comes later                                                              | shadcn Skeleton                                            | Pre-1.0  | S    | T-1110g | Done    |
| Checkbox                        | C     | Task lists and settings in the panel                                                                             | Flutter `Checkbox`, Expo UI Checkbox                       | Pre-1.0  | S    | T-1110h | Done    |
| Radio / RadioGroup              | C     | Choosing one of a few options                                                                                    | Flutter `Radio`, SwiftUI `Picker(.radioGroup)`             | Pre-1.0  | M    | T-1110h | Done    |
| SegmentedControl                | C     | Switching views or modes in a narrow panel                                                                       | SwiftUI `Picker(.segmented)`, Cupertino sliding segmented  | Pre-1.0  | M    | T-1110h | Done    |
| Stepper                         | C     | Adjusting timer length or volume by steps                                                                        | SwiftUI `Stepper`                                          | Pre-1.0  | S    | T-1110h | Done    |
| Tabs / Pages                    | C     | Several pages in one panel (for example Today, Week); tabs shipped, page dots may follow                         | SwiftUI `TabView`, Flutter `TabBar`/`PageView`             | Pre-1.0  | M    | T-1110h | Done    |
| Component gallery               | —     | Every component and variant in the simulator, also used for snapshots                                            | Storybook, Flutter Gallery                                 | Pre-1.0  | M    | T-1110i | Done    |
| Docs                            | —     | `components.md` updates, a `@notcho/ui` page and a "write a component" guide                                     | shadcn docs                                                | Pre-1.0  | M    | T-1110j | Done    |
| Sparkline / mini chart          | P     | CPU, network, stocks or heart rate at a glance; drawing it from `Stack` bars costs too many nodes                | SwiftUI Charts, Expo UI                                    | Post-1.0 | L    | T-1110k | Planned |
| Marquee / ticker                | P     | Long song titles in a compact slot; scrolling must be host-timed (`Text` `marquee` prop)                         | macOS Now Playing, CSS marquee                             | Post-1.0 | M    | T-1110l | Planned |
| Menu                            | P     | Overflow actions without taking panel space; needs the native popup                                              | SwiftUI `Menu`, Expo UI `ContextMenu`                      | Post-1.0 | L    | T-1110m | Planned |
| Animation hint (shimmer, pulse) | P     | Shimmering Skeleton and live or recording dots, without plugin frames                                            | SwiftUI `.symbolEffect`, Flutter implicit animations       | Post-1.0 | M    | T-1110n | Planned |
| Gauge                           | C     | Battery, CPU or a goal as a ring with a value in the middle; becomes a primitive only if a partial arc is needed | SwiftUI `Gauge`                                            | Post-1.0 | S    | T-1110o | Planned |
| MediaControls                   | C     | The main notch use case: artwork, title, play/pause/skip, scrubber                                               | macOS Now Playing, Dynamic Island                          | Post-1.0 | M    | T-1110o | Planned |
| Grid                            | C     | Rows of tiles (shortcuts, devices) built from `Stack` rows with a fixed column count                             | SwiftUI `Grid`, Flutter `GridView`                         | Post-1.0 | S    | T-1110o | Planned |
| Stat                            | C     | A label, a big value and a change, for dashboard-style plugins                                                   | Tremor or shadcn dashboard blocks                          | Post-1.0 | S    | T-1110o | Planned |

## Not planned

- **Modal, Sheet or Dialog.** The panel is already a transient surface, and a second layer over the notch fights the shape.
- **Navigation stacks.** Tabs or Pages cover the need in a panel this size.
- **Free font sizes.** Text stays on the §10.5 styles so it follows Dynamic Type.
- **DatePicker.** Rare in a notch. It can be revisited as a primitive after 1.0 if a plugin asks for one.
