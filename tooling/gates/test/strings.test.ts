import { describe, expect, it } from "vitest";
import { loadConfig } from "../src/config.ts";
import { catalogKeys, checkStrings, infoPlistKeys, scanSwift, stringsLinter } from "../src/strings.ts";
import { fakePorts } from "./fakes.ts";

const root = "/repo";
const config = loadConfig(undefined);
const APP = "hosts/macos/NotchoHost";
const KIT = "hosts/macos/NotchoHostKit/Sources/NotchoHostKit";
const PROJECT = "hosts/macos/project.yml";
const INFO = `${APP}/InfoPlist.xcstrings`;

const catalog = (keys: Record<string, string>, sourceLanguage = "en") =>
  JSON.stringify({
    sourceLanguage,
    strings: Object.fromEntries(
      Object.entries(keys).map(([key, value]) => [key, { localizations: { en: { stringUnit: { state: "translated", value } } } }]),
    ),
    version: "1.0",
  });
const english = (...keys: string[]) => catalog(Object.fromEntries(keys.map((key) => [key, key])));

const setup = (files: Record<string, string>) => {
  const fake = fakePorts({ files: Object.fromEntries(Object.entries(files).map(([path, text]) => [`${root}/${path}`, text])) });
  return { fake, ctx: { root, config, ports: fake.ports } };
};

describe("scanSwift", () => {
  const keys = (text: string) => scanSwift(text).map(({ key }) => key);

  it("reads each literal with its line", () => {
    expect(scanSwift('let a = "One"\n\nlet b = "two words"')).toEqual([
      { key: "One", line: 1, localized: false, exempt: false },
      { key: "two words", line: 3, localized: false, exempt: false },
    ]);
  });

  it("writes an interpolation as %@, and reads literals nested in it", () => {
    expect(keys('Text("Allow \\(a ?? "") (\\(f(b, (c))))?")')).toEqual(["", "Allow %@ (%@)?"]);
  });

  it("decodes escapes", () => {
    expect(keys('"a\\nb\\t\\"c\\" \\\\ \\u{2026}\\0"')).toEqual(['a\nb\t"c" \\ …\0']);
  });

  it("skips comments, raw strings and multi-line strings", () => {
    expect(keys('// "Hidden words"\n/* "Also hidden" */ let a = #"{"id":"Raw text"}"#\nlet b = """\nMany lines\n"""\nlet c = "x"')).toEqual(
      ["x"],
    );
  });

  it("ends an unterminated literal at the line's end", () => {
    expect(scanSwift('let a = "open\nlet b = "next"')).toEqual([
      { key: "open", line: 1, localized: false, exempt: false },
      { key: "next", line: 2, localized: false, exempt: false },
    ]);
  });

  it("stops at the end of the text: a trailing backslash, an unclosed comment or raw string", () => {
    expect(keys('let a = "a\\')).toEqual(["a"]);
    expect(keys('let a = "a" /* open "B c"')).toEqual(["a"]);
    expect(keys('let a = #"open "B c"')).toEqual([]);
  });

  it("marks what SwiftUI and String(localized:) localize: the first argument", () => {
    const localized = (text: string) => scanSwift(text).map(({ localized }) => localized);
    for (const call of [
      'String(localized: "A b")',
      'String(\n  localized: "A b", bundle: .module)',
      'Text("A b")',
      'SwiftUI.Text("A b")',
      'Button("A b") {}',
      'Toggle("A b", isOn: $on)',
      'Label("A b", systemImage: "x")',
      'Section("A b") {}',
      'Picker("A b", selection: $s) {}',
      'LabeledContent("A b") {}',
      'view.alert(\n  "A b", isPresented: $p)',
      '.confirmationDialog("A b", isPresented: $p)',
      '.help("A b")',
      '.accessibilityLabel("A b")',
    ]) {
      expect(localized(call)[0], call).toBe(true);
    }
    for (const call of ['Text(verbatim: "A b")', 'NSButton(title: "A b")', 'Label("A b", systemImage: "x")', 'f(Text("a"), "A b")']) {
      expect(localized(call).at(-1), call).toBe(false);
    }
  });

  it("exempts switch patterns and lines marked not localized", () => {
    const exempt = (text: string) => scanSwift(text).map(({ exempt }) => exempt);
    expect(exempt('case "Stack": "Shown words"')).toEqual([true, false]);
    expect(exempt('log("A line") // not localized: a log\nlog("B line")\nlog("C line")')).toEqual([true, true, false]);
    expect(exempt('// not localized: a log\nlog(\n  "A line")')).toEqual([false]);
  });
});

describe("catalogKeys", () => {
  it("reads an English catalog's keys", () => {
    expect(catalogKeys(english("A", "B %@"))).toEqual({ keys: ["A", "B %@"], problems: [] });
  });

  it("writes every format specifier as %@", () => {
    expect(catalogKeys(english("%lld of %d, %1$@ %2$lf %u")).keys).toEqual(["%@ of %@, %@ %@ %@"]);
  });

  it.each([
    ["not JSON", "{", ["isn't a String Catalog (JSON with a strings object)"]],
    ["without strings", "[]", ["isn't a String Catalog (JSON with a strings object)"]],
    ["in another source language", catalog({ A: "A" }, "fr"), ["has source language fr, not en"]],
  ])("refuses a catalog %s", (_what, text, problems) => {
    expect(catalogKeys(text)).toEqual({ keys: [], problems });
  });

  it("refuses a key without an English value", () => {
    const text = JSON.stringify({
      sourceLanguage: "en",
      strings: {
        Empty: { localizations: { en: { stringUnit: { value: "" } } } },
        French: { localizations: { fr: { stringUnit: { value: "Français" } } } },
        Bare: {},
        Good: { localizations: { en: { stringUnit: { value: "Good" } } } },
      },
    });
    expect(catalogKeys(text)).toEqual({
      keys: ["Empty", "French", "Bare", "Good"],
      problems: ["“Empty” has no English value", "“French” has no English value", "“Bare” has no English value"],
    });
  });
});

describe("infoPlistKeys", () => {
  it("keys the app's Info.plist text as InfoPlist.xcstrings does: a bundle key by name, a type's name by its text", () => {
    const yml = [
      "        UTExportedTypeDeclarations:",
      "          - UTTypeDescription: Notcho Plugin",
      "          - CFBundleTypeName:  Notcho Plugin ",
      "        INFOPLIST_KEY_LSUIElement: true",
      "        INFOPLIST_KEY_CFBundleDisplayName: Notcho",
      "        INFOPLIST_KEY_NSHumanReadableCopyright: © Notcho",
      "        INFOPLIST_KEY_NSCameraUsageDescription: To scan",
      "        INFOPLIST_KEY_CFBundleName: Notcho",
      "        PRODUCT_NAME: Notcho",
    ].join("\n");
    expect(infoPlistKeys(yml)).toEqual([
      "Notcho Plugin",
      "CFBundleDisplayName",
      "NSHumanReadableCopyright",
      "NSCameraUsageDescription",
      "CFBundleName",
    ]);
  });
});

describe("checkStrings", () => {
  it("passes when every user-facing literal is localized and every key is in its catalog", () => {
    const { ctx } = setup({
      [`${APP}/Menu.swift`]: 'Text("Hello")\nlet id = "dev.notcho"\nlet s = String(localized: "Hi \\(name)")',
      [`${APP}/Localizable.xcstrings`]: english("Hello", "Hi %@"),
      [`${KIT}/Model.swift`]: 'let t = String(localized: "Quit \\(n)", bundle: .module)',
      [`${KIT}/Resources/Localizable.xcstrings`]: english("Quit %lld"),
    });
    expect(checkStrings(ctx)).toEqual([]);
  });

  it.each(["Two words", "Capitalized", "“Quoted” name", "lower case words"])("flags the hard-coded user-facing literal %j", (literal) => {
    const { ctx } = setup({ [`${APP}/A.swift`]: `\nlet a = "${literal}"`, [`${APP}/Localizable.xcstrings`]: english() });
    expect(checkStrings(ctx)).toEqual([`${APP}/A.swift:2 hard-codes “${literal}”: localize it, or mark the line // not localized: <why>`]);
  });

  it.each(["id", "dev.notchonotcho.notcho", "/System/Applications/Console.app", "NSScreenNumber", "kCGWindowLayer", "%@ (%@)", ""])(
    "lets %j through: it isn't prose",
    (literal) => {
      const { ctx } = setup({ [`${APP}/A.swift`]: `let a = "${literal}"`, [`${APP}/Localizable.xcstrings`]: english() });
      expect(checkStrings(ctx)).toEqual([]);
    },
  );

  it("only reads the host's sources: not its tests, manifests, generated code or build output", () => {
    const { ctx } = setup({
      "hosts/macos/NotchoHostKit/Package.swift": 'let p = Package(name: "Notcho Kit")',
      [`${KIT}/../../Tests/NotchoHostKitTests/ATests.swift`]: 'let a = "Hard coded"',
      "hosts/macos/NotchoCoreFFI/Sources/NotchoCoreFFI/generated/core.swift": 'let a = "Hard coded"',
      "hosts/macos/build/Derived.swift": 'let a = "Hard coded"',
      "packages/x/A.swift": 'let a = "Hard coded"',
    });
    expect(checkStrings(ctx)).toEqual([]);
  });

  it("names a key the catalog lacks, a localized literal no catalog serves, and a key nothing uses", () => {
    const { ctx } = setup({
      [`${APP}/A.swift`]: 'Text("Missing")\nText("Kept")',
      [`${APP}/Localizable.xcstrings`]: english("Kept", "Stale"),
      "hosts/macos/Other/B.swift": 'Text("Orphan")',
    });
    expect(checkStrings(ctx)).toEqual([
      `${APP}/A.swift:1 localizes “Missing”, which ${APP}/Localizable.xcstrings lacks`,
      "hosts/macos/Other/B.swift:1 localizes “Orphan”, but no Localizable.xcstrings serves it",
      `${APP}/Localizable.xcstrings has “Stale”, which no source uses`,
    ]);
  });

  it("reports a catalog's own problems and an unreadable catalog", () => {
    const { ctx, fake } = setup({ [`${APP}/Localizable.xcstrings`]: catalog({ A: "" }) });
    fake.ports.listFiles = () => [`${APP}/Localizable.xcstrings`, `${KIT}/Resources/Localizable.xcstrings`];
    expect(checkStrings(ctx)).toEqual([
      `${APP}/Localizable.xcstrings: “A” has no English value`,
      `${KIT}/Resources/Localizable.xcstrings: could not be read`,
      `${APP}/Localizable.xcstrings has “A”, which no source uses`,
    ]);
  });

  it("passes when InfoPlist.xcstrings has exactly the Info.plist text of project.yml", () => {
    const { ctx } = setup({
      [PROJECT]: "INFOPLIST_KEY_CFBundleDisplayName: Notcho\nUTTypeDescription: Notcho Plugin",
      [INFO]: catalog({ CFBundleDisplayName: "Notcho", "Notcho Plugin": "Notcho Plugin" }),
    });
    expect(checkStrings(ctx)).toEqual([]);
  });

  it("names Info.plist text InfoPlist.xcstrings lacks, a key project.yml doesn't use, and a key without English", () => {
    const { ctx } = setup({
      [PROJECT]: "INFOPLIST_KEY_CFBundleDisplayName: Notcho\nCFBundleTypeName: Notcho Plugin",
      [INFO]: catalog({ CFBundleDisplayName: "", Stale: "Stale" }),
    });
    expect(checkStrings(ctx)).toEqual([
      `${INFO}: “CFBundleDisplayName” has no English value`,
      `${INFO} lacks “Notcho Plugin”, which ${PROJECT} puts in the Info.plist`,
      `${INFO} has “Stale”, which ${PROJECT} doesn't put in the Info.plist`,
    ]);
  });

  it("names a missing InfoPlist.xcstrings, and needs none without project.yml", () => {
    expect(checkStrings(setup({ [PROJECT]: "INFOPLIST_KEY_CFBundleDisplayName: Notcho" }).ctx)).toEqual([`${INFO}: could not be read`]);
    expect(checkStrings(setup({ [INFO]: english() }).ctx)).toEqual([]);
  });

  it("reports an unreadable source", () => {
    const { ctx, fake } = setup({});
    fake.ports.listFiles = () => [`${APP}/A.swift`];
    expect(checkStrings(ctx)).toEqual([`${APP}/A.swift: could not be read`]);
  });
});

describe("stringsLinter", () => {
  it("matches the host's Swift sources and its catalogs", () => {
    for (const path of [`${APP}/A.swift`, `${APP}/Localizable.xcstrings`, `${KIT}/Resources/Localizable.xcstrings`, INFO, PROJECT]) {
      expect(stringsLinter.matches(path)).toBe(true);
    }
    for (const path of [
      `${KIT}/../../Tests/T/ATests.swift`,
      "hosts/macos/NotchoHostKit/Package.swift",
      "packages/a/A.swift",
      `${KIT}/InfoPlist.xcstrings`,
      "hosts/project.yml",
      "a.swift",
    ]) {
      expect(stringsLinter.matches(path)).toBe(false);
    }
  });

  it("is skipped without host sources", () => {
    expect(stringsLinter.skipReason(setup({}).ctx)).toBe("no macOS host sources");
    expect(stringsLinter.skipReason(setup({ [`${APP}/A.swift`]: "" }).ctx)).toBeNull();
  });

  it("logs each problem and fails, whatever files are staged; there is nothing to fix", () => {
    const { ctx, fake } = setup({ [`${APP}/A.swift`]: 'let a = "Hard coded"' });
    const [step] = stringsLinter.check(ctx, [`${APP}/A.swift`]);
    expect(typeof step === "function" && step(ctx)).toBe(false);
    expect(fake.logs).toEqual([`✗ ${APP}/A.swift:1 hard-codes “Hard coded”: localize it, or mark the line // not localized: <why>`]);
    expect(stringsLinter.fix(ctx)).toEqual([]);
  });

  it("passes a clean repository", () => {
    const { ctx } = setup({ [`${APP}/A.swift`]: 'let a = "id"' });
    const [step] = stringsLinter.check(ctx);
    expect(typeof step === "function" && step(ctx)).toBe(true);
  });
});
