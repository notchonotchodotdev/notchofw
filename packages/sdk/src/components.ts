import type { Child, ComponentType } from "./element.ts";
import type {
  ButtonProps,
  DateTextProps,
  IconName,
  IconProps,
  ImageProps,
  MenuItemProps,
  MenuProps,
  OverlayProps,
  PlainProps,
  PressableProps,
  ProgressBarProps,
  ProgressRingProps,
  SliderProps,
  SpacerProps,
  SparklineProps,
  StackProps,
  TextFieldProps,
  TextFormat,
  TextProps,
  ToggleProps,
} from "./protocol.ts";

/** Text a `Text` takes as children: strings only, so numbers are formatted on purpose (§11.8). */
export type TextChild = string | boolean | null | undefined | readonly TextChild[];

type Container = { children?: Child };
type Leaf = { children?: never };

// A button needs a label, an icon or both; an icon-only button needs an accessibility label (§10.5, §19).
type ButtonContent = { label: string } | { label?: never; icon: IconName; accessibilityLabel: string };

/** The JSX props of each built-in component: its generated wire props, plus children and handlers (§10.5). */
export interface ComponentPropsMap {
  Stack: StackProps & Container;
  Overlay: OverlayProps & Container;
  Spacer: SpacerProps & Leaf;
  Divider: PlainProps & Leaf;
  Text: Omit<TextProps, "value" | "format"> &
    (
      | { value: string; format?: never; children?: never }
      | { value?: never; format?: never; children: TextChild }
      | { value?: never; format: TextFormat; children?: never }
    );
  DateText: DateTextProps & Leaf;
  Icon: IconProps & Leaf;
  Image: ImageProps & Leaf;
  Button: ButtonProps & ButtonContent & Leaf & { onPress?: () => void };
  Toggle: ToggleProps & Leaf & { onChange?: (value: boolean) => void };
  Slider: SliderProps & Leaf & { onChange?: (value: number) => void; onCommit?: (value: number) => void };
  ProgressBar: ProgressBarProps & Leaf;
  ProgressRing: ProgressRingProps & Leaf;
  TextField: TextFieldProps & Leaf & { onChange?: (value: string) => void; onSubmit?: (value: string) => void };
  List: PlainProps & Container;
  Pressable: PressableProps & Container & { onPress?: () => void };
  Sparkline: SparklineProps & Leaf;
  // A menu's trigger needs a label or an icon, as a button does.
  Menu: MenuProps & ButtonContent & Container;
  MenuItem: MenuItemProps & Leaf & { onSelect?: () => void };
}

/** The JSX props of the built-in component `T`. */
export type ComponentProps<T extends ComponentType> = ComponentPropsMap[T];

// Built-in components (§10.5). Each is its own name: JSX looks its props up in `JSX.IntrinsicElements`.
/** Lays its children out in a row or a column, with `spacing`, `align`, `justify` and a box style. */
export const Stack = "Stack";
/** Draws its children on top of one another, placed by `align`, with a box style. */
export const Overlay = "Overlay";
/** Takes the free space along its stack, at least `minLength`. */
export const Spacer = "Spacer";
/** A thin line between sections of the expanded view. */
export const Divider = "Divider";
/** Text, from `value` or a host-formatted `format` (a number, a date or a relative time). */
export const Text = "Text";
/** A clock, time, timer or relative date that the host redraws itself, with no plugin renders. */
export const DateText = "DateText";
/** One of the curated icons, by `name` (an SF Symbol on the Mac). */
export const Icon = "Icon";
/** A PNG, JPEG, GIF or WebP from the package's `assets/` or an `https:` URL the plugin may fetch. */
export const Image = "Image";
/** A button with a `label`, an `icon` or both; `onPress` runs with a user gesture. */
export const Button = "Button";
/** An on/off switch with a `label`; the host owns the value while the user flips it. */
export const Toggle = "Toggle";
/** A value between `min` and `max`; `onChange` while dragging, `onCommit` at the end. */
export const Slider = "Slider";
/** A bar filled to `value` (0–1), or indeterminate when `value` is left out. */
export const ProgressBar = "ProgressBar";
/** A ring filled to `value` (0–1), or indeterminate when `value` is left out. */
export const ProgressRing = "ProgressRing";
/** A text input; `onChange` as the user types, `onSubmit` on Return. */
export const TextField = "TextField";
/** A scrolling list of its children, in the expanded view. */
export const List = "List";
/** Makes its children one pressable control; `onPress` runs with a user gesture. */
export const Pressable = "Pressable";
/** A small line or bar chart of up to 256 `values`, oldest first; check `ctx.supports("component.Sparkline")`. */
export const Sparkline = "Sparkline";
/** A button that opens a native menu of its `MenuItem` children; check `ctx.supports("component.Menu")`. */
export const Menu = "Menu";
/** One action in a `Menu`; `onSelect` runs with a user gesture. */
export const MenuItem = "MenuItem";
