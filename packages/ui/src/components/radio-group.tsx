/** @jsxImportSource @notcho/sdk */
import { type Child, createContext, type Element, Icon, Pressable, Stack, Text, useContext } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

const Group = createContext<{ value: string | undefined; onChange: (value: string) => void } | null>(null);
/** A radio's place among its group's radios, as VoiceOver reads it: "2 of 3". */
const Position = createContext<string | undefined>(undefined);

export interface RadioGroupProps extends LayoutProps {
  /** The selected radio's value; one that no radio has selects none. */
  value: string | undefined;
  /** Called with a pressed radio's value; the group shows `value` until you pass the new one. */
  onChange: (value: string) => void;
  /** Its `Radio`s, and anything else to show between them. */
  children?: Child;
}

/** A column of `Radio`s of which one is selected (expanded slot only). */
export function RadioGroup({ value, onChange, children, ...layout }: RadioGroupProps): Child {
  const t = useTheme();
  const items = ([children] as unknown[]).flat(Number.POSITIVE_INFINITY) as Child[];
  const count = items.filter(isRadio).length;
  let index = 0;
  return (
    <Group.Provider value={{ value, onChange }}>
      <Stack spacing={t.space.xs} {...layout}>
        {items.map((item) =>
          isRadio(item) ? <Position.Provider value={`${++index} of ${count}`}>{item}</Position.Provider> : item,
        )}
      </Stack>
    </Group.Provider>
  );
}

// Only the group's own children count: a Radio inside another component of yours is in the group but has no position.
const isRadio = (item: Child): item is Element => (item as Element | null)?.type === Radio;

export interface RadioProps extends LayoutProps {
  value: string;
  label: string;
  /** Sends nothing and is announced dimmed. */
  disabled?: boolean;
}

/** One option of the `RadioGroup` around it, read by VoiceOver as a radio button, selected or not, and its position. */
export function Radio({ value, label, disabled = false, ...layout }: RadioProps): Child {
  const t = useTheme();
  const group = useContext(Group);
  const position = useContext(Position);
  if (!group) throw new Error("A Radio must be inside a RadioGroup.");
  const selected = group.value === value;
  return (
    <Pressable
      onPress={() => group.onChange(value)}
      disabled={disabled}
      accessibilityRole="radio"
      accessibilityState={{ selected }}
      {...(position && { accessibilityValue: position })}
      {...layout}
    >
      <Stack
        direction="row"
        spacing={t.space.md}
        align="center"
        height={t.size.control.sm}
        minWidth={t.size.control.sm}
      >
        <Icon
          name={selected ? "circle-filled" : "circle"}
          size={t.size.icon.md}
          color={selected ? t.colors.accent : t.colors.muted}
          accessibilityHidden
        />
        <Text
          value={label}
          style={t.text.body.style}
          weight={t.text.body.weight}
          color={disabled ? t.colors.subtle : t.colors.foreground}
          lines={1}
        />
      </Stack>
    </Pressable>
  );
}
