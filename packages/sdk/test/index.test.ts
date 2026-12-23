import * as sdk from "@notcho/sdk";
import { expect, it } from "vitest";

it("exports the components, Fragment and hooks from the package root", () => {
  expect(Object.keys(sdk).sort()).toEqual(
    [
      "Button",
      "DateText",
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
      "useCallback",
      "useEffect",
      "useMemo",
      "useRef",
      "useState",
    ].sort(),
  );
});
