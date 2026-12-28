import { describe, expect, it } from "vitest";
import { checkManifest, jsonErrorAt } from "../src/manifest.ts";

const valid = {
  $schema: "https://notchonotcho.dev/schema/manifest-v1.json",
  schemaVersion: 1,
  id: "com.example.focus",
  name: "Focus",
  version: "1.0.0",
  description: "A Pomodoro timer in your notch",
  author: "Example",
  category: "alert",
  presentation: "on-demand",
  engines: { notcho: "^1.0.0" },
  permissions: ["notch.alert", "storage"],
};

const check = (fields: Record<string, unknown>, base: Record<string, unknown> = valid) =>
  checkManifest(JSON.stringify({ ...base, ...fields }));
const messages = (fields: Record<string, unknown>, base?: Record<string, unknown>) =>
  check(fields, base).findings.map((f) => `${f.level}: ${f.message}`);
const errors = (fields: Record<string, unknown>) => messages(fields).filter((m) => m.startsWith("error"));

describe("manifest checks (spec §12.2)", () => {
  it("accepts the spec's example and reports its permissions", () => {
    expect(check({})).toEqual({ findings: [], permissions: ["notch.alert", "storage"] });
  });

  it("defaults permissions to none and accepts an optional field set to null", () => {
    const { permissions: _, ...rest } = valid;
    expect(check({ category: "widget", description: null, author: null, $schema: null }, rest)).toEqual({ findings: [], permissions: [] });
  });

  it.each([
    ["*", true],
    [">=0.9.0", true],
    ["^0.9.0 || ^1.0.0", true],
    ["^1.0.0", false],
    [">=1.0.0-rc.1", false],
    ["^1.2.0", false],
  ])("warns when a paid plugin's engines.notcho %s allows a host that doesn't check licenses: %s", (range, warns) => {
    const license = { marketplace: "market.notchonotcho.dev" };
    expect(messages({ license, engines: { notcho: range } })).toEqual(
      warns
        ? [
            `warning: engines.notcho \`${range}\` allows notcho older than 1.0.0, which runs a paid plugin without checking its license: require ^1.0.0 or later`,
          ]
        : [],
    );
    // A free plugin may run anywhere, and a range that doesn't read is an error already.
    expect(messages({ engines: { notcho: range } })).toEqual([]);
    expect(messages({ license, engines: { notcho: "nope" } })).toEqual([
      "error: engines.notcho: `nope` is not a semver range such as ^1.0.0",
    ]);
    expect(messages({ license, engines: {} })).toEqual(["error: engines.notcho is required"]);
  });

  it("puts every finding on notcho.json", () => {
    expect(check({ name: "" }).findings).toEqual([{ level: "error", file: "notcho.json", message: "name: a name is 1 to 40 characters" }]);
  });

  it("refuses text that is not JSON, or JSON that is not an object", () => {
    expect(checkManifest("{ nope").findings).toEqual([
      { level: "error", file: "notcho.json", line: 1, column: 3, message: expect.stringMatching(/^not valid JSON: /) },
    ]);
    expect(checkManifest("{ nope").permissions).toBeUndefined();
    for (const text of ["[]", "null", "3"]) {
      expect(checkManifest(text)).toEqual({
        findings: [{ level: "error", file: "notcho.json", message: "the manifest must be a JSON object" }],
        permissions: undefined,
      });
    }
  });

  it("says where text that isn't JSON goes wrong, by line and column", () => {
    const [finding] = checkManifest('{\n  "schemaVersion": 1,\n  "id": }').findings;
    expect(finding).toEqual({
      level: "error",
      file: "notcho.json",
      line: 3,
      column: 9,
      message: expect.stringMatching(/^not valid JSON: /),
    });
  });

  it("suggests the closest known value for a typo in a category, presentation or permission", () => {
    expect(errors({ category: "widgt", presentation: "ondemand", permissions: ["notch.alert", "netwrk"] })).toEqual([
      "error: category: `widgt` is not one of alert, media, progress, widget, ambient: did you mean `widget`?",
      "error: presentation: `ondemand` is not one of persistent, on-demand: did you mean `on-demand`?",
      "error: permissions: `netwrk` is not one of notch.alert, storage, network, clipboard.read, clipboard.write, openUrl: did you mean `network`?",
    ]);
  });

  it("refuses a missing or unsupported schemaVersion and checks nothing else", () => {
    expect(messages({ schemaVersion: undefined, id: "BAD" })).toEqual(["error: schemaVersion is required"]);
    expect(messages({ schemaVersion: 2, id: "BAD" })).toEqual([
      "error: schemaVersion 2 is not supported; this version of notcho reads schema version 1",
    ]);
    expect(check({ schemaVersion: "1" }).permissions).toBeUndefined();
  });

  it("reports every missing required field, not only the first", () => {
    expect(checkManifest('{ "schemaVersion": 1 }').findings.map((f) => f.message)).toEqual([
      "id is required",
      "name is required",
      "version is required",
      "category is required",
      "presentation is required",
      "engines is required",
    ]);
  });

  it("refuses fields of the wrong type", () => {
    expect(errors({ id: 5, name: [], version: 1, description: 2, author: {}, $schema: true, engines: "1" })).toEqual([
      "error: $schema: must be a string",
      "error: id: must be a string",
      "error: name: must be a string",
      "error: version: must be a string",
      "error: description: must be a string",
      "error: author: must be a string",
      "error: engines: must be an object with a `notcho` range",
    ]);
    expect(errors({ engines: {} })).toEqual(["error: engines.notcho is required"]);
    expect(errors({ engines: { notcho: 1 } })).toEqual(["error: engines.notcho: must be a string"]);
    expect(errors({ keepPageOnUpdate: "no" })).toEqual(["error: keepPageOnUpdate: must be true or false"]);
    expect(errors({ updates: "http://example.com/feed.json" })).toEqual([
      "error: updates: `http://example.com/feed.json` is not an https URL, such as https://example.com/feed.json",
    ]);
    expect(errors({ updates: 1 })).toEqual(["error: updates: must be a string"]);
    expect(errors({ license: { marketplace: "" } })).toEqual([
      "error: license.marketplace: must name a marketplace, such as market.notchonotcho.dev",
    ]);
    expect(errors({ license: "market" })).toEqual(["error: license: must be an object with a `marketplace` name"]);
  });

  it.each([
    ["Com.Example.Focus", "use lowercase letters, digits, `-` and `.` only"],
    ["com.example.fo_cus", "use lowercase letters, digits, `-` and `.` only"],
    [`com.example.${"a".repeat(117)}`, "an id is at most 128 characters"],
    ["com..focus", "an id has no empty segment (no leading, trailing or double dot)"],
    [".com.example.focus", "an id has no empty segment (no leading, trailing or double dot)"],
    ["com.example.", "an id has no empty segment (no leading, trailing or double dot)"],
    ["com.focus", "an id is reverse-DNS with at least 3 segments, e.g. com.example.focus"],
    ["dev.notchonotcho.focus", "ids starting with `dev.notchonotcho.` or `com.apple.` are reserved"],
    ["com.apple.focus", "ids starting with `dev.notchonotcho.` or `com.apple.` are reserved"],
  ])("refuses the id %s", (id, message) => {
    expect(errors({ id })).toEqual([`error: id: ${message}`]);
  });

  it("accepts ids of exactly 128 characters, digits and dashes", () => {
    expect(errors({ id: `com.example.${"a".repeat(116)}` })).toEqual([]);
    expect(errors({ id: "com.my-company2.focus-timer" })).toEqual([]);
    expect(errors({ id: "dev.notchonotchoes.focus" })).toEqual([]);
  });

  it("counts a name in characters, 1 to 40, ignoring surrounding space for emptiness", () => {
    expect(errors({ name: "x".repeat(40) })).toEqual([]);
    expect(errors({ name: "🍅".repeat(40) })).toEqual([]);
    for (const name of ["", "   ", "x".repeat(41)]) expect(errors({ name })).toEqual(["error: name: a name is 1 to 40 characters"]);
  });

  it("takes a default locale and localized names and descriptions by language tag", () => {
    expect(
      errors({ defaultLocale: "pt-BR", localized: { fr: { name: "Concentration", description: "Un minuteur" }, "de-AT": {} } }),
    ).toEqual([]);
    expect(errors({ defaultLocale: "english" })).toEqual([
      "error: defaultLocale: `english` is not a BCP 47 language tag such as en or pt-BR",
    ]);
    expect(errors({ defaultLocale: 1 })).toEqual(["error: defaultLocale: must be a string"]);
    expect(errors({ localized: [] })).toEqual(["error: localized: must be an object of names and descriptions by language"]);
    expect(errors({ localized: { en_US: {}, fr: "Concentration", de: { name: "x".repeat(41), description: 2 } } })).toEqual([
      "error: localized: `en_US` is not a BCP 47 language tag such as en or pt-BR",
      "error: localized.fr: must be an object with `name` and `description`",
      "error: localized.de.name: a name is 1 to 40 characters",
      "error: localized.de.description: must be a string",
    ]);
    expect(messages({ localized: { fr: { title: "x" } } })).toEqual(["warning: unknown field `localized.fr.title` ignored"]);
    expect(errors({ localized: null })).toEqual([]);
  });

  it("needs an exact semver version and a semver range", () => {
    for (const version of [
      "1.0.0-beta.1+build.5",
      "10.20.30",
      "0.0.0",
      "1.0.0-0.3.7",
      "1.0.0-x.7.z.92",
      "1.0.0-x-y.1a",
      "1.0.0+20130313144700",
    ]) {
      expect(errors({ version }), version).toEqual([]);
    }
    for (const version of [
      "1.0",
      "v1.0.0",
      " 1.0.0",
      "latest",
      "01.0.0",
      "1.02.0",
      "1.0.03",
      "1.0.0-01",
      "1.0.0-a.01",
      "1.0.0-",
      "1.0.0+",
      "1.0.0+a.",
    ]) {
      expect(errors({ version })).toEqual([`error: version: \`${version}\` is not a semver version such as 1.0.0`]);
    }
    for (const notcho of [">=1.0.0 <2.0.0", "1.x", "^1.0.0-beta.1"]) expect(errors({ engines: { notcho } })).toEqual([]);
    expect(errors({ engines: { notcho: "not a range" } })).toEqual([
      "error: engines.notcho: `not a range` is not a semver range such as ^1.0.0",
    ]);
  });

  it("needs a known category and presentation", () => {
    expect(errors({ category: "game", presentation: "always" })).toEqual([
      "error: category: `game` is not one of alert, media, progress, widget, ambient; it may need a newer notcho (engines.notcho is `^1.0.0`)",
      "error: presentation: `always` is not one of persistent, on-demand; it may need a newer notcho (engines.notcho is `^1.0.0`)",
    ]);
    expect(errors({ category: 1 })).toEqual(["error: category: must be a string"]);
  });

  it("checks permissions: a list of known ones, each listed once", () => {
    expect(errors({ permissions: "storage" })).toEqual(["error: permissions: must be a list of permissions"]);
    expect(check({ permissions: "storage" }).permissions).toBeUndefined();
    expect(errors({ permissions: ["notch.alert", "camera", 3] })).toEqual([
      "error: permissions: `camera` is not one of notch.alert, storage, network, clipboard.read, clipboard.write, openUrl; it may need a newer notcho (engines.notcho is `^1.0.0`)",
      "error: permissions: `3`: must be a string",
    ]);
    expect(check({ permissions: ["notch.alert", "camera"] }).permissions).toEqual(["notch.alert"]);
  });

  it("says a value it lacks may need a newer notcho, naming engines.notcho when it is a string", () => {
    const hint = "it may need a newer notcho";
    expect(errors({ category: "game", engines: { notcho: ">=1.4.0" } })).toEqual([
      `error: category: \`game\` is not one of alert, media, progress, widget, ambient; ${hint} (engines.notcho is \`>=1.4.0\`)`,
    ]);
    for (const engines of [undefined, { notcho: 1 }, "^1.4.0"])
      expect(errors({ category: "game", engines })).toContain(
        `error: category: \`game\` is not one of alert, media, progress, widget, ambient; ${hint}`,
      );
    expect(errors({ permissions: ["notch.alert", "storage", "storage"] })).toEqual(["error: permissions: `storage` is listed twice"]);
  });

  it("needs notch.alert for the alert category", () => {
    expect(errors({ permissions: ["storage"] })).toEqual(["error: category `alert` needs the `notch.alert` permission"]);
    expect(errors({ permissions: ["storage"], category: "media" })).toEqual([]);
  });

  it("needs network.hosts with the network permission", () => {
    const permissions = ["notch.alert", "network"];
    expect(errors({ permissions })).toEqual(["error: network.hosts is required with the `network` permission"]);
    expect(errors({ permissions, network: {} })).toEqual(["error: network.hosts is required with the `network` permission"]);
    expect(errors({ permissions, network: null })).toEqual(["error: network.hosts is required with the `network` permission"]);
    expect(errors({ permissions, network: { hosts: null } })).toEqual(["error: network.hosts is required with the `network` permission"]);
    expect(errors({ permissions, network: { hosts: [] } })).toEqual(["error: network.hosts: list at least one host"]);
    expect(errors({ permissions, network: { hosts: ["api.example.com", "*.example.org", "xn--bcher-kva.example"] } })).toEqual([]);
    expect(errors({ permissions, network: "x" })).toEqual(["error: network: must be an object with a `hosts` list"]);
    expect(errors({ permissions, network: { hosts: "x" } })).toEqual(["error: network.hosts: must be a list of hostnames"]);
  });

  it("reports every bad host", () => {
    const hosts = [
      "",
      "https://example.com",
      "example.com/api",
      "[::1]",
      "example.com:443",
      "bücher.example",
      "Example.com",
      "*.",
      "*",
      "a.*.example.com",
      "-a.example.com",
      "a-.example.com",
      "a..example.com",
      `${"a".repeat(64)}.com`,
      "a_b.example.com",
      "192.168.0.1",
      "localhost",
      7,
    ];
    expect(errors({ permissions: ["notch.alert", "network"], network: { hosts } })).toEqual([
      "error: network.hosts: `7`: must be a string",
      "error: network.hosts: ``: a host must not be empty",
      "error: network.hosts: `https://example.com`: no scheme: write the hostname only",
      "error: network.hosts: `example.com/api`: no path: write the hostname only",
      "error: network.hosts: `[::1]`: IP addresses are not allowed",
      "error: network.hosts: `example.com:443`: no port: write the hostname only",
      "error: network.hosts: `bücher.example`: write internationalised names in punycode (xn--…)",
      "error: network.hosts: `Example.com`: hostnames are lowercase",
      "error: network.hosts: `*.`: a hostname is needed after `*.`",
      "error: network.hosts: `*`: a hostname is needed after `*.`",
      "error: network.hosts: `a.*.example.com`: a wildcard is only allowed as a single leading `*.`",
      "error: network.hosts: `-a.example.com`: each label is 1 to 63 letters, digits or inner `-`",
      "error: network.hosts: `a-.example.com`: each label is 1 to 63 letters, digits or inner `-`",
      "error: network.hosts: `a..example.com`: each label is 1 to 63 letters, digits or inner `-`",
      `error: network.hosts: \`${"a".repeat(64)}.com\`: each label is 1 to 63 letters, digits or inner \`-\``,
      "error: network.hosts: `a_b.example.com`: each label is 1 to 63 letters, digits or inner `-`",
      "error: network.hosts: `192.168.0.1`: IP addresses are not allowed",
      "error: network.hosts: `localhost`: a hostname has at least two labels, e.g. example.com",
    ]);
    expect(
      errors({
        permissions: ["notch.alert", "network"],
        network: { hosts: [`${"a".repeat(63)}.com`, "example.123abc", "example.abc123"] },
      }),
    ).toEqual([]);
    expect(errors({ permissions: ["notch.alert", "network"], network: { hosts: ["10.0.0.10"] } })).toEqual([
      "error: network.hosts: `10.0.0.10`: IP addresses are not allowed",
    ]);
  });

  it("warns about hosts without the network permission and about unknown fields", () => {
    expect(
      messages({ network: { hosts: ["example.com"], proxy: true }, icon: "x.png", engines: { notcho: "^1.0.0", node: "20" } }),
    ).toEqual([
      "warning: unknown field `icon` ignored",
      "warning: unknown field `engines.node` ignored",
      "warning: unknown field `network.proxy` ignored",
      "warning: network.hosts is ignored without the `network` permission",
    ]);
    expect(messages({ network: { hosts: [] } })).toEqual([]);
    expect(messages({ network: null })).toEqual([]);
  });

  it("checks app.updates' shape, saying what it holds", () => {
    expect(errors({ app: { updates: "https://example.com/appcast.xml" } })).toEqual([
      "error: app.updates: must be an object with `feedUrl` and `publicKey`",
    ]);
    expect(errors({ app: { updates: {} } })).toEqual([
      "error: app.updates.feedUrl is required",
      "error: app.updates.publicKey is required",
    ]);
  });

  it("checks a build section's shape, as the host reads it", () => {
    expect(errors({ build: { sdk: "1.0.0", abi: 0 } })).toEqual([]);
    expect(errors({ build: { sdk: "1.0.0", abi: 4294967295 } })).toEqual([]);
    expect(errors({ build: "x" })).toEqual(["error: build: must be an object with `sdk` and `abi`"]);
    expect(errors({ build: {} })).toEqual(["error: build.sdk is required", "error: build.abi is required"]);
    expect(errors({ build: { sdk: "1.0.0", abi: null } })).toEqual(["error: build.abi is required"]);
    for (const abi of [-1, 4294967296, 1.5, "1"]) {
      expect(errors({ build: { sdk: "1.0.0", abi } })).toEqual(["error: build.abi: must be a whole number from 0 to 4294967295"]);
    }
    const written = (abi: string) => checkManifest(JSON.stringify(valid).replace(/}$/, `, "build": { "sdk": "1", "abi": ${abi} } }`));
    expect(written("1.0").findings.map((f) => f.message)).toEqual(["build.abi: must be a whole number from 0 to 4294967295"]);
    expect(written("1").findings).toEqual([]);
  });

  it("counts only Unicode white space as an empty name", () => {
    expect(errors({ name: "\v" })).toEqual(["error: name: a name is 1 to 40 characters"]);
  });

  it("reports all problems at once", () => {
    expect(errors({ id: "X", name: "", version: "1", category: "game" })).toHaveLength(4);
  });
});

describe("jsonErrorAt", () => {
  it("finds nothing wrong with JSON", () => {
    for (const text of [
      '{ "a": [1, -2.5e+3, 0, 1E2, true, false, null, "x\\n\\u00e9\\"\\\\/"], "b": {}, "c": [] }\n',
      "[]",
      "[ ]",
      "{ }",
      "[1.25, 1e10]",
      ' \t\r\n"s"',
      "0",
    ]) {
      expect(jsonErrorAt(text), text).toBeUndefined();
    }
  });

  it("points at where each kind of mistake starts, counting lines and columns from 1", () => {
    const cases: [string, number, number][] = [
      ["", 1, 1],
      ["{", 1, 2],
      ['{ "a": 1, }', 1, 11],
      ['{ "a" 1 }', 1, 7],
      ["{ a: 1 }", 1, 3],
      ['{ "a": 1 "b": 2 }', 1, 10],
      ["[1 2]", 1, 4],
      ["[1,]", 1, 4],
      ["[1", 1, 3],
      ['["a\tb"]', 1, 2],
      ['["\\x"]', 1, 2],
      ['["\\x", "b"]', 1, 2],
      ['"\\u12"', 1, 1],
      ["'a'", 1, 1],
      ["01", 1, 2],
      ["-", 1, 1],
      ["1.", 1, 2],
      ["1e", 1, 2],
      ["tru", 1, 1],
      ["nul", 1, 1],
      ["{}\n  x", 2, 3],
      ['{\n  "a": [\n    1,\n    ]\n}', 4, 5],
    ];
    for (const [text, line, column] of cases) expect(jsonErrorAt(text), JSON.stringify(text)).toEqual({ line, column });
  });
});
