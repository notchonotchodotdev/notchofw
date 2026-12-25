import * as sdk from "@notcho/sdk";
import { expect, it } from "vitest";
import { BRIDGE_ABI } from "../../../crates/notcho-protocol/generated/ts/protocol.ts";

it("exports the components, Fragment, hooks, stores, host APIs, errors and definePlugin from the package root", () => {
  expect(Object.keys(sdk).sort()).toEqual(
    [
      "ABI_VERSION",
      "Button",
      "DateText",
      "definePlugin",
      "format",
      "Divider",
      "Fragment",
      "Icon",
      "Image",
      "List",
      "Menu",
      "MenuItem",
      "Overlay",
      "Pressable",
      "ProgressBar",
      "ProgressRing",
      "Slider",
      "Spacer",
      "Sparkline",
      "Stack",
      "Text",
      "TextField",
      "Toggle",
      "persistedStore",
      "isDevelopment",
      "mode",
      "store",
      "createContext",
      "memo",
      "useCallback",
      "useContext",
      "useEffect",
      "useMemo",
      "useReducer",
      "useRef",
      "useState",
      "useStore",
      "clipboard",
      "notch",
      "openUrl",
      "storage",
      "useDisplay",
      "useNotchState",
      "usePermissions",
      "usePlatform",
      "usePreferences",
      "t",
      "GestureRequiredError",
      "NetworkBlockedError",
      "PermissionDeniedError",
      "PermissionNotDeclaredError",
      "StorageQuotaError",
    ].sort(),
  );
});

it("exports the bridge ABI version that `notcho build` records as build.abi (§11.7)", () => {
  expect(sdk.ABI_VERSION).toBe(1);
  expect(sdk.ABI_VERSION, "the protocol's one definition").toBe(BRIDGE_ABI);
});
