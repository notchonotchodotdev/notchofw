import type { Child, ComponentType } from "./element.ts";
import type {
  ButtonProps,
  DateTextProps,
  IconName,
  IconProps,
  ImageProps,
  OverlayProps,
  PlainProps,
  PressableProps,
  ProgressBarProps,
  ProgressRingProps,
  SliderProps,
  SpacerProps,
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
}

/** The JSX props of the built-in component `T`. */
export type ComponentProps<T extends ComponentType> = ComponentPropsMap[T];

// Built-in components (§10.5). Each is its own name: JSX looks its props up in `JSX.IntrinsicElements`.
export const Stack = "Stack";
export const Overlay = "Overlay";
export const Spacer = "Spacer";
export const Divider = "Divider";
export const Text = "Text";
export const DateText = "DateText";
export const Icon = "Icon";
export const Image = "Image";
export const Button = "Button";
export const Toggle = "Toggle";
export const Slider = "Slider";
export const ProgressBar = "ProgressBar";
export const ProgressRing = "ProgressRing";
export const TextField = "TextField";
export const List = "List";
export const Pressable = "Pressable";
