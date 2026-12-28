// Generated from crates/notcho-protocol by `bun run format`; don't edit it by hand.

export type Point = { x: number, y: number, };

export type Size = { width: number, height: number, };

export type Rect = { x: number, y: number, width: number, height: number };

export type DisplayId = string;

export type DisplayInfo = { id: DisplayId, bounds: Rect, scale: number, notch: Rect | null, menuBarHeight: number, isBuiltin: boolean, };

export type HostEvent = { "type": "displaysChanged", "value": Array<DisplayInfo> } | { "type": "pointer", "value": PointerEvent } | { "type": "key", "value": KeyEvent } | { "type": "hotkey", "value": { display: DisplayId, } } | { "type": "focus", "value": boolean } | { "type": "uiEvent", "value": UiEvent } | { "type": "appearanceChanged", "value": Appearance } | { "type": "system", "value": SystemEvent } | { "type": "clipboardText", "value": { requestId: RequestId, text: string | null, } } | { "type": "permissionDecision", "value": PermissionDecision } | { "type": "permissionCancelled", "value": { requestId: RequestId, } } | { "type": "selectPage", "value": { plugin: string, } };

export type PointerEvent = { display: DisplayId, kind: PointerKind, };

export type PointerKind = { "type": "enter" } | { "type": "exit" } | { "type": "move", "value": Point } | { "type": "click", "value": Point } | { "type": "clickOutside" };

export type Modifiers = { control: boolean, option: boolean, shift: boolean, command: boolean, };

export type Key = { "type": "escape" } | { "type": "return" } | { "type": "tab" } | { "type": "left" } | { "type": "right" } | { "type": "character", "value": string } | { "type": "function", "value": number };

export type KeyEvent = { key: Key, modifiers: Modifiers, };

export type Appearance = { reduceMotion: boolean, increaseContrast: boolean, 
/**
 * BCP 47, e.g. `en-CA`: the region's formats.
 */
locale: string, rightToLeft: boolean, 
/**
 * The user's preferred languages, BCP 47, the first preferred first.
 */
languages: Array<string>, colorScheme: ColorScheme, };

export type SystemEvent = { "type": "willSleep" } | { "type": "didWake" } | { "type": "screenLocked" } | { "type": "screenUnlocked" } | { "type": "clockChanged" } | { "type": "fullScreenChanged", "value": { display: DisplayId, on: boolean, } };

export type RequestId = number;

export type UiEvent = { revision: number, handler: HandlerId, value: UiValue, };

export type UiValue = null | boolean | number | string;

export type PermissionDecision = { requestId: RequestId, granted: Array<Permission>, };

export type Permission = "notch.alert" | "storage" | "network" | "clipboard.read" | "clipboard.write" | "openUrl";

export type OpenedBy = "user" | "alert";

export type NotchState = { "type": "hidden" } | { "type": "idle" } | { "type": "peek" } | { "type": "expanding", "value": { openedBy: OpenedBy, focused: boolean, } } | { "type": "expanded", "value": { openedBy: OpenedBy, focused: boolean, } } | { "type": "collapsing" };

export type PublicState = "hidden" | "compact" | "peek" | "expanded";

export type Seq = number;

export type Spring = { response: number, dampingFraction: number, };

export type Animation = { "type": "none" } | { "type": "spring", "value": Spring } | { "type": "crossFade" };

export type StateFrame = { seq: Seq, state: NotchState, display: DisplayId, 
/**
 * The shape's frame in global coordinates.
 */
frame: Rect, animation: Animation, 
/**
 * The look to draw and hit-test the shape with (§9.1), resolved and clamped by the core:
 * every field is set, except `border` and `shadow` when there is none.
 */
appearance: NotchAppearance, 
/**
 * Whose trees the notch shows (§9.5), as the core decided, so hosts never infer it. A
 * frame from a core that predates it shows none.
 */
visible: VisiblePlugins, };

export type VisiblePlugins = { compact: string | null, page: string | null, 
/**
 * Every page in order (§9.2) while `page` shows, for the page dots; empty otherwise, and
 * from a core that predates it.
 */
pages: Array<string>, };

export type RenderFrame = { seq: Seq, plugin: string, 
/**
 * The plugin's tree revision, which its UI events refer back to (§10.3).
 */
revision: number, slots: { [key in Slot]?: Node | null }, };

export type Slot = "compactLeading" | "compactTrailing" | "expanded";

export type Node = { 
/**
 * `None` when absent, or in production when it repeated a sibling's key.
 */
key?: string, handlers?: { [key in string]: HandlerId }, children?: Array<Node>, } & ({ "type": "Stack", "props": StackProps } | { "type": "Overlay", "props": OverlayProps } | { "type": "Spacer", "props": SpacerProps } | { "type": "Divider", "props": PlainProps } | { "type": "Text", "props": TextProps } | { "type": "DateText", "props": DateTextProps } | { "type": "Icon", "props": IconProps } | { "type": "Image", "props": ImageProps } | { "type": "Button", "props": ButtonProps } | { "type": "Toggle", "props": ToggleProps } | { "type": "Slider", "props": SliderProps } | { "type": "ProgressBar", "props": ProgressBarProps } | { "type": "ProgressRing", "props": ProgressRingProps } | { "type": "TextField", "props": TextFieldProps } | { "type": "List", "props": PlainProps } | { "type": "Pressable", "props": PressableProps } | { "type": "Sparkline", "props": SparklineProps } | { "type": "Menu", "props": MenuProps } | { "type": "MenuItem", "props": MenuItemProps });

export type Component = { "type": "Stack", "props": StackProps } | { "type": "Overlay", "props": OverlayProps } | { "type": "Spacer", "props": SpacerProps } | { "type": "Divider", "props": PlainProps } | { "type": "Text", "props": TextProps } | { "type": "DateText", "props": DateTextProps } | { "type": "Icon", "props": IconProps } | { "type": "Image", "props": ImageProps } | { "type": "Button", "props": ButtonProps } | { "type": "Toggle", "props": ToggleProps } | { "type": "Slider", "props": SliderProps } | { "type": "ProgressBar", "props": ProgressBarProps } | { "type": "ProgressRing", "props": ProgressRingProps } | { "type": "TextField", "props": TextFieldProps } | { "type": "List", "props": PlainProps } | { "type": "Pressable", "props": PressableProps } | { "type": "Sparkline", "props": SparklineProps } | { "type": "Menu", "props": MenuProps } | { "type": "MenuItem", "props": MenuItemProps };

export type HandlerId = string;

export type Color = string;

export type ImageSrc = string;

export type Direction = "row" | "column";

export type Align = "start" | "center" | "end" | "stretch";

export type Justify = "start" | "center" | "end" | "between";

export type OverlayAlign = "topStart" | "top" | "topEnd" | "start" | "center" | "end" | "bottomStart" | "bottom" | "bottomEnd";

export type TextStyle = "largeTitle" | "title" | "headline" | "body" | "callout" | "subheadline" | "footnote" | "caption";

export type TextWeight = "regular" | "medium" | "semibold" | "bold";

export type TextFormat = { "number": { value: number, style?: NumberStyle, 
/**
 * An ISO 4217 code such as `EUR`; required by, and only allowed with, the `currency` style.
 */
currency?: string, minimumFractionDigits?: number, maximumFractionDigits?: number, notation?: Notation, } } | { "date": { 
/**
 * Epoch milliseconds.
 */
value: number, dateStyle?: DateLength, timeStyle?: DateLength, } } | { "relative": { 
/**
 * At most 1e12 either way.
 */
value: number, unit: RelativeUnit, } };

export type NumberStyle = "decimal" | "percent" | "currency";

export type Notation = "standard" | "compact";

export type DateLength = "full" | "long" | "medium" | "short";

export type RelativeUnit = "second" | "minute" | "hour" | "day" | "week" | "month" | "year";

export type DateStyle = "clock" | "time" | "timer" | "relative";

export type ImageFit = "contain" | "cover";

export type ButtonVariant = "primary" | "secondary" | "plain" | "destructive";

export type AccessibilityRole = "button" | "checkbox" | "radio" | "tab" | "link" | "header" | "image" | "progressbar" | "adjustable" | "alert";

export type AccessibilityState = { selected?: boolean, 
/**
 * Read only with the `checkbox` or `radio` role.
 */
checked?: boolean, disabled?: boolean, };

export type StackProps = { direction?: Direction, spacing?: number, align?: Align, justify?: Justify, animation?: AnimationHint, 
/**
 * Fills the box, padding included.
 */
background?: Color, 
/**
 * Corner radius in points: above 0 it clips the children to the corners, and above half the
 * shorter side it draws a capsule.
 */
radius?: number, 
/**
 * The border's colour; the default border colour (`tertiary`) when only a width is given.
 */
borderColor?: Color, 
/**
 * The border's width in points, drawn inside the box; 1 when only a colour is given.
 */
borderWidth?: number, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type OverlayProps = { align?: OverlayAlign, 
/**
 * Fills the box, padding included.
 */
background?: Color, 
/**
 * Corner radius in points: above 0 it clips the children to the corners, and above half the
 * shorter side it draws a capsule.
 */
radius?: number, 
/**
 * The border's colour; the default border colour (`tertiary`) when only a width is given.
 */
borderColor?: Color, 
/**
 * The border's width in points, drawn inside the box; 1 when only a colour is given.
 */
borderWidth?: number, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type SpacerProps = { minLength?: number, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type PlainProps = { 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type TextProps = { 
/**
 * The text; a `Text` has a `value` or a `format`, not both.
 */
value?: string, format?: TextFormat, style?: TextStyle, color?: Color, lines?: number, weight?: TextWeight, 
/**
 * Digits of one width, so a number that changes doesn't shift the text around it.
 */
tabularDigits?: boolean, 
/**
 * Scrolls the text on one line when it doesn't fit its box; sent as its options.
 */
marquee?: boolean | Marquee, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type DateTextProps = { 
/**
 * Epoch milliseconds within ±8.64e15; required by every style except `clock`.
 */
date?: number, style: DateStyle, countsDown?: boolean, 
/**
 * `Text`'s `style`; named apart from `style`, which says what the date shows.
 */
textStyle?: TextStyle, weight?: TextWeight, color?: Color, 
/**
 * Digits of one width, so a ticking time doesn't jitter; on unless set to `false`.
 */
tabularDigits?: boolean, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type IconProps = { name: IconName, size?: number, color?: Color, animation?: AnimationHint, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type ImageProps = { src: ImageSrc, fit?: ImageFit, radius?: number, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type ButtonProps = { label?: string, icon?: IconName, variant?: ButtonVariant, 
/**
 * Tints the control (a primary button's fill, another button's label, a slider's track);
 * the variant's own colour when left out. Contrast against it is the plugin's to keep.
 */
color?: Color, accessibilityLabel?: string, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type ToggleProps = { value: boolean, label: string, accessibilityLabel?: string, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type SliderProps = { value: number, min: number, max: number, 
/**
 * `None` for a continuous slider.
 */
step?: number, 
/**
 * Tints the control (a primary button's fill, another button's label, a slider's track);
 * the variant's own colour when left out. Contrast against it is the plugin's to keep.
 */
color?: Color, accessibilityLabel?: string, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type ProgressBarProps = { 
/**
 * 0 to 1; left out for indeterminate.
 */
value?: number, color?: Color, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type ProgressRingProps = { 
/**
 * 0 to 1; left out for indeterminate.
 */
value?: number, size?: number, lineWidth?: number, color?: Color, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type TextFieldProps = { value: string, placeholder?: string, accessibilityLabel?: string, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type PressableProps = { 
/**
 * Draws it as it is but sends no `onPress`, and tells VoiceOver it is dimmed.
 */
disabled?: boolean, accessibilityLabel?: string, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type SparklineKind = "line" | "bar";

export type SparklineProps = { values: Array<number>, kind?: SparklineKind, color?: Color, 
/**
 * A line's width in points.
 */
lineWidth?: number, 
/**
 * Fills the area under a line; bars are always filled.
 */
fill?: boolean, 
/**
 * The value at the bottom; the lowest value when left out.
 */
min?: number, 
/**
 * The value at the top; the highest value when left out.
 */
max?: number, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type MenuProps = { label?: string, icon?: IconName, accessibilityLabel?: string, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type MenuItemProps = { label: string, icon?: IconName, 
/**
 * Drawn in red, as an action that deletes or can't be undone.
 */
destructive?: boolean, 
/**
 * Drawn dimmed, and can't be chosen.
 */
disabled?: boolean, 
/**
 * Space between the edges and the content, in points.
 */
padding?: number, width?: number, height?: number, minWidth?: number, maxWidth?: number, 
/**
 * This component's share of a `Stack`'s free space; no effect elsewhere.
 */
grow?: number, 
/**
 * 0 (transparent) to 1 (opaque, the default), for the component and what it holds.
 */
opacity?: number, accessibilityHidden?: boolean, accessibilityRole?: AccessibilityRole, accessibilityState?: AccessibilityState, 
/**
 * What assistive technology reads as the node's value ("3 of 5"); at most 4 KB, as every
 * string prop (§10.2).
 */
accessibilityValue?: string, };

export type Marquee = { 
/**
 * Points a second.
 */
speed?: number, 
/**
 * Seconds it waits before it starts scrolling.
 */
delay?: number, };

export type AnimationHint = "none" | "shimmer" | "pulse";

export type Manifest = { $schema?: string, schemaVersion: number, id: string, name: string, version: string, description?: string, author?: string, category: Category, presentation: Presentation, engines: Engines, permissions?: Array<Permission>, network?: Network, build?: Build, 
/**
 * The language of the plugin's own strings and the catalog `t()` falls back to (BCP 47).
 */
defaultLocale?: string, 
/**
 * The name and description in other languages, by BCP 47 tag.
 */
localized?: { [key in string]: Localized }, 
/**
 * Whether an update of the installed plugin keeps the notch open on its page (§9.5).
 * Default: `true`.
 */
keepPageOnUpdate?: boolean, 
/**
 * The `https://` URL of the plugin's signed update feed (§13.6). Default: none.
 */
updates?: string, 
/**
 * The marketplace whose license the plugin needs to run (§13.6). Default: none, free.
 */
license?: License, 
/**
 * The standalone app built from the plugin (M23).
 */
app?: App, };

export type Engines = { notcho: string, };

export type Network = { hosts?: Array<string>, };

export type License = { 
/**
 * The marketplace's name, as the host knows its license keys: `market.notchonotcho.dev`.
 */
marketplace: string, };

export type Localized = { name?: string, description?: string, };

export type App = { 
/**
 * The app's name, 1–40 characters. Default: the plugin's `name`.
 */
name?: string, 
/**
 * Reverse-DNS of letters, digits and `-`. Default: the plugin's `id`.
 */
bundleId?: string, 
/**
 * A square PNG of at least 1024 px, under `assets/`. Default: notcho's placeholder icon.
 */
icon?: string, 
/**
 * Three whole numbers, as `CFBundleShortVersionString`. Default: the plugin's `version`
 * without a pre-release or build.
 */
version?: string, 
/**
 * Default: `Copyright © <author>` when the plugin has an `author`.
 */
copyright?: string, 
/**
 * Default: `utilities`.
 */
category?: AppCategory, 
/**
 * The oldest macOS the app runs on, 14 or later. Default: `14.0`.
 */
minimumSystemVersion?: string, 
/**
 * Where the app looks for its updates (Sparkle 2, ADR 0030). Default: none, so it never updates itself.
 */
updates?: AppUpdates, };

export type AppCategory = "business" | "developer-tools" | "education" | "entertainment" | "finance" | "games" | "graphics-design" | "healthcare-fitness" | "lifestyle" | "medical" | "music" | "news" | "photography" | "productivity" | "reference" | "social-networking" | "sports" | "travel" | "utilities" | "video" | "weather";

export type AppUpdates = { 
/**
 * The appcast's https URL.
 */
feedUrl: string, 
/**
 * The EdDSA public key Sparkle's `generate_keys` prints: 32 bytes in base64.
 */
publicKey: string, };

export type Category = "alert" | "media" | "progress" | "widget" | "ambient";

export type Presentation = "persistent" | "on-demand";

export type Build = { sdk: string, abi: number, };

export type Hello = { versions: Array<number>, };

export type PluginLoaded = { plugin: string, version: string, };

export type PluginUnloaded = { plugin: string, };

export type PluginError = { plugin: string, message: string, };

export type LogLevel = "debug" | "info" | "warn" | "error";

export type PluginLog = { plugin: string, level: LogLevel, message: string, };

export type ErrorPayload = { code: string, message: string, requestId?: string, };

export type ClipboardRead = { requestId: RequestId, };

export type ClipboardWrite = { text: string, };

export type UrlOpen = { url: string, };

export type PermissionRequest = { id: RequestId, plugin: string, name: string, author?: string, version: string, permissions: Array<Permission>, 
/**
 * Set on an update: the prompt warns that the package replaces the installed plugin.
 */
replaces?: Replaces, 
/**
 * Shown already granted: on an update, the previous grants that are still asked for.
 */
preselected: Array<Permission>, 
/**
 * Who signed the package (ADR 0031); unset when it is unsigned, which the prompt warns of.
 */
signer?: Signer, };

export type Replaces = { version: string, 
/**
 * The new version is lower, so the user must confirm it explicitly.
 */
downgrade: boolean, 
/**
 * The new version needs a license and the installed one doesn't, so the prompt says so and
 * that declining keeps the free version (NOT-547).
 */
paid: boolean, };

export type Signer = { 
/**
 * The developer key's fingerprint: `3f2a 91c0 7be4 05d1`.
 */
fingerprint: string, 
/**
 * The marketplace that countersigned it, named for "checked by".
 */
marketplace?: string, 
/**
 * An update of a plugin installed unsigned: the prompt says the plugin is now signed.
 */
newlySigned: boolean, };

export type PermissionDismiss = { requestId: RequestId, };

export type HostNotice = { severity: Severity, 
/**
 * The plugin it is about, if any.
 */
plugin?: string, message: string, };

export type Severity = "info" | "warning" | "error";

export type ImageReady = { plugin: string, src: string, width: number, height: number, url: string, };

export type DevLoad = { manifest: Record<string, unknown>, bundle: string, sourceMap?: string, assets?: { [key in string]: string }, restart?: boolean, };

export type PluginPermissions = { plugin: string, declared: Array<Permission>, granted: Array<Permission>, };

export type PermissionSet = { plugin: string, granted: Array<Permission>, };

export type NetworkExchange = { plugin: string, method: string, url: string, status?: number, error?: string, 
/**
 * Milliseconds from the call to its answer.
 */
ms: number, };

export type Arbitration = { plugins: Array<PluginArbitration>, };

export type PluginArbitration = { plugin: string, compact: CompactOwnership, 
/**
 * Its latest alert's decision, until it leaves the stage; none before its first alert.
 */
alert?: AlertDecision, };

export type CompactOwnership = { "type": "owner" } | { "type": "inactive" } | { "type": "outRanked", "value": string };

export type AlertDecision = { "type": "shown" } | { "type": "refused", "value": AlertReason } | { "type": "waiting", "value": AlertReason };

export type AlertReason = { "type": "notLoaded" } | { "type": "noPage" } | { "type": "tooSoon" } | { "type": "alreadyQueued" } | { "type": "expired" } | { "type": "revoked" } | { "type": "belowOwner", "value": string } | { "type": "notchBusy" } | { "type": "userPointing" } | { "type": "outRanked", "value": string } | { "type": "firstFrame" };

export type PluginStorage = { plugin: string, values: Record<string, unknown>, refused?: string, };

export type StorageSet = { plugin: string, key: string, value?: string, };

export type PlatformSet = { platform: Platform, };

export type DevReload = { restart?: boolean, };

export type PluginIdentity = { id: string, version: string, };

export type Platform = "macos" | "windows" | "linux";

export type Environment = "app" | "simulator" | "test";

export type LayoutDirection = "ltr" | "rtl";

export type ColorScheme = "light" | "dark";

export type Preferences = { 
/**
 * BCP 47, the first preferred first.
 */
languages: Array<string>, layoutDirection: LayoutDirection, reduceMotion: boolean, increaseContrast: boolean, colorScheme: ColorScheme, };

export type LoadInfo = { plugin: PluginIdentity, hostVersion: string, platform: Platform, environment: Environment, 
/**
 * What `PluginContext.supports` reports; order doesn't matter.
 */
features: Array<string>, 
/**
 * This load's number (the host's hot-reload count), so handler ids are never reused (§11.8).
 */
generation: number, 
/**
 * The plugin's stored values, read synchronously by the SDK (§11.5); `null` when the
 * manifest doesn't declare `storage`.
 */
storage: StorageSnapshot | null, 
/**
 * What `usePermissions` starts from: the permissions the manifest declares that the user
 * granted, in the manifest's order; the core then calls the bundle's `onPermissionsChange`.
 */
granted: Array<Permission>, 
/**
 * What `usePreferences` starts from; the core then calls the bundle's `onPreferencesChange`.
 */
preferences: Preferences, 
/**
 * The plugin's message catalogs (`locales/<tag>.json`), by language, for `t()` (§11.2); left
 * out when it has none.
 */
locales?: Record<string, Record<string, string>>, 
/**
 * The manifest's `defaultLocale`, the catalog `t()` falls back to before English.
 */
defaultLocale?: string, 
/**
 * What `useNotchState` starts from; the core then calls the bundle's `onStateChange`.
 */
state: PublicState, 
/**
 * The plugin's display, for `useDisplay`; the core then calls the bundle's `onDisplayChange`.
 */
display: DisplayInfo, 
/**
 * The keyed stores' values its last copy's `onUnload` answered, when a hot reload starts it
 * (§11.4, §16); absent on any other load.
 */
stores?: Record<string, unknown>, };

export type StorageSnapshot = { values: Record<string, unknown>, 
/**
 * The most the store may hold: UTF-8 bytes of each key plus its value as JSON.
 */
quotaBytes: number, };

export type Corners = { top?: number, bottom?: number, };

export type CornerRadius = { compact?: Corners, expanded?: Corners, };

export type NotchPosition = "center" | "left" | "right";

export type Offset = { x: number, };

export type Border = { width: number, color: Color, };

export type Shadow = { radius: number, opacity: number, };

export type NotchAppearance = { cornerRadius?: CornerRadius, position?: NotchPosition, offset?: Offset, background?: Color, border?: Border, 
/**
 * For the expanded panel only.
 */
shadow?: Shadow, spring?: Spring, };

export type SizePreset = "small" | "medium" | "large";

export type CompactSize = SizePreset | { width: number, };

export type ExpandedSize = SizePreset | { width: number, height: number, };

export type ExpandOptions = { 
/**
 * How long the alert stays open, in milliseconds: any number, which the core turns into a
 * duration (§9.4); anything else is left out.
 */
duration?: number, };

export type StorageEntry = { key: string, value: unknown, };

export type FetchArgs = { method: string, url: string, 
/**
 * Name and value pairs, sent in order. Values are byte strings: one character per byte.
 */
headers: Array<[string, string]>, 
/**
 * Base64 on the wire, since the bridge carries JSON.
 */
body: string, };

export type FetchReply = { 
/**
 * The URL of the last exchange, after any redirects.
 */
url: string, redirected: boolean, status: number, 
/**
 * Name and value pairs, as received. Values are byte strings: one character per byte.
 */
headers: Array<[string, string]>, 
/**
 * Base64 on the wire, since the bridge carries JSON.
 */
body: string, };

export type HostApi = "notch.setActive" | "notch.expand" | "notch.collapse" | "notch.setExpandedSize" | "notch.setCompactSize" | "notch.setAppearance" | "storage.set" | "storage.delete" | "fetch" | "fetch.abort" | "clipboard.readText" | "clipboard.writeText" | "openUrl";

export type HostCall = { id: RequestId, api: HostApi, args: unknown, };

export type HostReply = { id: RequestId, outcome: HostOutcome, };

export type HostOutcome = { "type": "ok", "value": unknown } | { "type": "error", "value": HostError };

export type HostError = { name: HostErrorName, message: string, };

export type HostErrorName = "PermissionNotDeclaredError" | "PermissionDeniedError" | "GestureRequiredError" | "NetworkBlockedError" | "StorageQuotaError" | "TypeError";

/** The bridge ABI (spec §11.7), recorded as `build.abi`. */
export const BRIDGE_ABI = 1;

/** The permission each host API needs (spec §11.3); `null` for none. */
export type HostApiPermissions = { "notch.setActive": null, "notch.expand": "notch.alert", "notch.collapse": null, "notch.setExpandedSize": null, "notch.setCompactSize": null, "notch.setAppearance": null, "storage.set": "storage", "storage.delete": "storage", "fetch": "network", "fetch.abort": "network", "clipboard.readText": "clipboard.read", "clipboard.writeText": "clipboard.write", "openUrl": "openUrl" };

/** A name from the curated icon set (spec §10.5). */
export type IconName = "play" | "pause" | "stop" | "skip-forward" | "skip-back" | "fast-forward" | "rewind" | "shuffle" | "repeat" | "volume" | "volume-low" | "volume-off" | "mic" | "mic-off" | "music" | "headphones" | "radio" | "video" | "camera" | "image" | "timer" | "clock" | "alarm" | "calendar" | "stopwatch" | "hourglass" | "check" | "check-circle" | "x" | "x-circle" | "alert" | "alert-circle" | "info" | "help" | "bell" | "bell-off" | "circle" | "circle-filled" | "star" | "heart" | "flag" | "bookmark" | "pin" | "message" | "mail" | "phone" | "phone-off" | "send" | "at-sign" | "user" | "users" | "share" | "battery" | "battery-low" | "battery-charging" | "wifi" | "wifi-off" | "bluetooth" | "cpu" | "hard-drive" | "monitor" | "laptop" | "keyboard" | "mouse" | "power" | "lock" | "unlock" | "key" | "shield" | "eye" | "eye-off" | "settings" | "sliders" | "sun" | "moon" | "cloud" | "cloud-rain" | "cloud-snow" | "cloud-lightning" | "wind" | "thermometer" | "droplet" | "umbrella" | "plus" | "minus" | "edit" | "trash" | "copy" | "clipboard" | "download" | "upload" | "refresh" | "search" | "filter" | "link" | "external-link" | "home" | "menu" | "more-horizontal" | "chevron-up" | "chevron-down" | "chevron-left" | "chevron-right" | "arrow-up" | "arrow-down" | "arrow-left" | "arrow-right" | "file" | "folder" | "globe" | "map-pin" | "navigation" | "zap" | "flame" | "coffee" | "gift" | "cart" | "dollar" | "code" | "terminal" | "git-branch" | "activity" | "trending-up" | "trending-down" | "bar-chart";

/** A colour name each host maps to its system colour (spec §10.5). */
export type ColorName = "primary" | "secondary" | "tertiary" | "accent" | "red" | "orange" | "yellow" | "green" | "mint" | "teal" | "cyan" | "blue" | "indigo" | "purple" | "pink" | "brown" | "gray" | "white" | "black";

/** The device names Windows reserves in every folder, lowercase, whatever the case or extension (spec §12.1). */
export const WINDOWS_DEVICE_NAMES: readonly string[] = ["con","prn","aux","nul","conin$","conout$","com1","com2","com3","com4","com5","com6","com7","com8","com9","com¹","com²","com³","lpt1","lpt2","lpt3","lpt4","lpt5","lpt6","lpt7","lpt8","lpt9","lpt¹","lpt²","lpt³"];
