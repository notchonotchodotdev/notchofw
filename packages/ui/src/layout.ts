import type { ComponentProps } from "@notcho/sdk";

/** The §10.6 layout props every component takes and passes to its root node, over its own (ADR 0019). */
export type LayoutProps = Pick<
  ComponentProps<"Stack">,
  "padding" | "width" | "height" | "minWidth" | "maxWidth" | "grow"
>;
