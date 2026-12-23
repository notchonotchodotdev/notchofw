import * as sdk from "@notcho/sdk";
import { expect, it } from "vitest";

it("exports the components, Fragment, hooks, stores and definePlugin from the package root", () => {
  expect(Object.keys(sdk).sort()).toEqual(
    [
      "Button",
      "DateText",
      "definePlugin",
      "Divider",
      "Fragment",
      "Icon",
      "Image",
      "List",
      "Overlay",
      "ProgressBar",
      "ProgressRing",
      "Slider",
      "Spacer",
      "Stack",
      "Text",
      "TextField",
      "Toggle",
      "persistedStore",
      "store",
      "useCallback",
      "useEffect",
      "useMemo",
      "useRef",
      "useState",
      "useStore",
    ].sort(),
  );
});
