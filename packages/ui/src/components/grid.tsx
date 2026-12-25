/** @jsxImportSource @notcho/sdk */
import { type Child, Stack } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface GridProps extends LayoutProps {
  /** Tiles a row, at least 1; a fraction is rounded down. */
  columns: number;
  /** Space between the tiles, both ways: the theme's `md` by default. */
  spacing?: number;
  children?: Child;
}

/** `children` as a flat list, without what draws nothing. */
const cells = (children: Child): Child[] =>
  Array.isArray(children)
    ? children.flatMap(cells)
    : children === null || children === undefined || typeof children === "boolean"
      ? []
      : [children];

/**
 * Its children in rows of `columns` tiles that share each row's width, as `Stack` rows: tiles shortcuts or devices. The
 * last row is padded with empty cells, so its tiles line up with those above.
 */
export function Grid({ columns, spacing, children, ...layout }: GridProps): Child {
  const t = useTheme();
  const gap = spacing ?? t.space.md;
  const across = Math.max(1, Math.floor(columns));
  const items = cells(children);
  const rows = Array.from({ length: Math.ceil(items.length / across) }, (_, row) =>
    items.slice(row * across, (row + 1) * across),
  );
  return (
    <Stack spacing={gap} {...layout}>
      {rows.map((row, r) => (
        <Stack key={r} direction="row" spacing={gap}>
          {Array.from({ length: across }, (_, c) => (
            <Stack key={c} grow={1}>
              {row[c]}
            </Stack>
          ))}
        </Stack>
      ))}
    </Stack>
  );
}
