import { describe, expect, it } from "vitest";
import { checkPermissionUsage, permissionFor, type Use } from "../src/permissions.ts";

describe("permissionFor (spec §11.3)", () => {
  it.each([
    [["notch", "expand"], { api: "notch.expand", permission: "notch.alert" }],
    [["storage", "set"], { api: "storage.set", permission: "storage" }],
    [["storage", "delete"], { api: "storage.delete", permission: "storage" }],
    [["storage", "get", "call"], { api: "storage.get", permission: "storage" }],
    [["storage"], { api: "storage", permission: "storage" }],
    [["persistedStore"], { api: "persistedStore", permission: "storage" }],
    [["fetch"], { api: "fetch", permission: "network" }],
    [["clipboard", "readText"], { api: "clipboard.readText", permission: "clipboard.read" }],
    [["clipboard", "writeText"], { api: "clipboard.writeText", permission: "clipboard.write" }],
    [["openUrl"], { api: "openUrl", permission: "openUrl" }],
    [["openUrl", "call"], { api: "openUrl", permission: "openUrl" }],
  ])("%j needs a permission", (path, expected) => {
    expect(permissionFor(path)).toEqual(expected);
  });

  it.each([[["notch", "setActive"]], [["notch", "collapse"]], [["notch"]], [["clipboard"]], [["Button"]], [[]], [["notch", "nope"]]])(
    "%j needs none",
    (path) => {
      expect(permissionFor(path)).toBeUndefined();
    },
  );
});

describe("checkPermissionUsage (spec §18)", () => {
  const use = (api: string, permission: Use["permission"], line: number): Use => ({
    api,
    permission,
    file: "src/index.tsx",
    line,
    column: 3,
  });

  it("is an error for each use of an undeclared permission and a warning for each declared one never used", () => {
    const uses = [use("notch.expand", "notch.alert", 1), use("storage.set", "storage", 2), use("notch.expand", "notch.alert", 9)];
    expect(checkPermissionUsage(uses, ["storage", "clipboard.read", "openUrl"])).toEqual([
      {
        level: "error",
        file: "src/index.tsx",
        line: 1,
        column: 3,
        message: "`notch.expand` needs the `notch.alert` permission: add `notch.alert` to permissions in notcho.json",
      },
      {
        level: "error",
        file: "src/index.tsx",
        line: 9,
        column: 3,
        message: "`notch.expand` needs the `notch.alert` permission: add `notch.alert` to permissions in notcho.json",
      },
      { level: "warning", file: "notcho.json", message: "the `clipboard.read` permission is declared but never used" },
      { level: "warning", file: "notcho.json", message: "the `openUrl` permission is declared but never used" },
    ]);
  });

  it("doesn't warn about a permission the bundle uses outside the sources, nor require one for it", () => {
    expect(checkPermissionUsage([], ["network", "openUrl"], ["network"])).toEqual([
      { level: "warning", file: "notcho.json", message: "the `openUrl` permission is declared but never used" },
    ]);
    expect(checkPermissionUsage([], [], ["network"])).toEqual([]);
  });

  it("finds nothing when declarations and uses match", () => {
    expect(checkPermissionUsage([use("storage", "storage", 1)], ["storage"])).toEqual([]);
    expect(checkPermissionUsage([], [])).toEqual([]);
  });
});
