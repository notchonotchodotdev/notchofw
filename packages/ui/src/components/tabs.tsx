/** @jsxImportSource @notcho/sdk */
import { type Child, Fragment, Pressable, Stack, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface TabsProps extends LayoutProps {
  /** The pages, in reading order; each `value` must be unique. A disabled one's tab sends nothing and is announced dimmed. */
  pages: readonly { value: string; label: string; content: Child; disabled?: boolean }[];
  /** The shown page's value; one that no page has shows the tabs alone. */
  value: string | undefined;
  /** Called with a pressed tab's value; the tabs show `value` until you pass the new one. */
  onChange: (value: string) => void;
}

/**
 * A row of tabs over the selected page (expanded slot only). Only the selected page is mounted: leaving a page
 * unmounts it, so state it should keep belongs above the tabs or in a store.
 */
export function Tabs({ pages, value, onChange, ...layout }: TabsProps): Child {
  const t = useTheme();
  const page = pages.find((p) => p.value === value);
  return (
    <Stack spacing={t.space.md} {...layout}>
      <Stack direction="row" spacing={t.space.xs}>
        {pages.map((p, i) => {
          const selected = p === page;
          return (
            <Pressable
              key={p.value}
              onPress={() => onChange(p.value)}
              disabled={p.disabled ?? false}
              accessibilityRole="tab"
              accessibilityState={{ selected }}
              accessibilityValue={`${i + 1} of ${pages.length}`}
            >
              <Stack
                height={t.size.icon.md}
                minWidth={t.size.control.sm}
                padding={t.space.sm}
                radius={t.radius.full}
                align="center"
                justify="center"
                {...(selected && { background: t.colors.surfaceRaised })}
              >
                <Text
                  value={p.label}
                  style={t.text.label.style}
                  weight={t.text.label.weight}
                  color={p.disabled ? t.colors.subtle : selected ? t.colors.foreground : t.colors.muted}
                  lines={1}
                />
              </Stack>
            </Pressable>
          );
        })}
      </Stack>
      {/* Keyed by its value, so two pages built from the same components never share their state. */}
      {page && <Fragment key={page.value}>{page.content}</Fragment>}
    </Stack>
  );
}
