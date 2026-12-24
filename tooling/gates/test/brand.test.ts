import { describe, expect, it } from "vitest";
import { BRAND_ALLOWLIST, brandLinter, checkBrand, findCapitalized } from "../src/brand.ts";
import { loadConfig } from "../src/config.ts";
import { fakePorts } from "./fakes.ts";

const root = "/repo";
const config = loadConfig(undefined);
const BRAND = "Notcho";

const setup = (files: Record<string, string>, git: { code: number; stdout?: string } = { code: 0 }) => {
  const fake = fakePorts({ files: Object.fromEntries(Object.entries(files).map(([path, text]) => [`${root}/${path}`, text])) });
  fake.on(
    (call) => call.command === "git",
    () => ({ code: git.code, stdout: git.stdout ?? Object.keys(files).join("\0") }),
  );
  return { fake, ctx: { root, config, ports: fake.ports } };
};
const run = (ctx: ReturnType<typeof setup>["ctx"], files?: readonly string[]) =>
  brandLinter.check(ctx, files).map((step) => (typeof step === "function" ? step(ctx) : "command"));

describe("findCapitalized", () => {
  it("finds the capitalized brand as a word, with its line", () => {
    expect(findCapitalized(`one\n${BRAND} is busy.\nquit ${BRAND}.app, ${BRAND}'s core and “${BRAND}” — ${BRAND}/1.0`)).toEqual([2, 3]);
  });

  it("allows the lowercase brand, CamelCase identifiers, other cases and other words", () => {
    expect(
      findCapitalized(
        `notcho, ${BRAND}HostKit, ${BRAND}Views, Is${BRAND}, ${BRAND}_x, x_${BRAND}, ${BRAND}2, NOTCHO_DEV_HOST, Notch, Notchos`,
      ),
    ).toEqual([]);
  });

  it("treats letters beyond ASCII as part of a word", () => {
    expect(findCapitalized(`é${BRAND} ${BRAND}é`)).toEqual([]);
  });

  it("names a line once however often the brand is on it", () => {
    expect(findCapitalized(`${BRAND} ${BRAND}`)).toEqual([1]);
  });
});

describe("checkBrand", () => {
  it("passes when every file writes the brand lowercase", () => {
    const { ctx } = setup({ "README.md": "# notcho\n", "src/a.ts": "import { NotchoHostKit } from 'x';\n" });
    expect(checkBrand(ctx)).toEqual([]);
  });

  it("names each file and line that capitalizes it, in docs, code and catalogs alike", () => {
    const { ctx } = setup({
      "docs/a.md": `fine\n${BRAND} is a framework.\n`,
      "packages/cli/src/app.ts": `const s = "${BRAND}.app isn't running";\n`,
      "hosts/macos/Localizable.xcstrings": `{ "Quit ${BRAND}": {} }\n`,
    });
    expect(checkBrand(ctx)).toEqual([
      `docs/a.md:2 writes “${BRAND}”: the brand is lowercase, “notcho”, even at the start of a sentence`,
      `packages/cli/src/app.ts:1 writes “${BRAND}”: the brand is lowercase, “notcho”, even at the start of a sentence`,
      `hosts/macos/Localizable.xcstrings:1 writes “${BRAND}”: the brand is lowercase, “notcho”, even at the start of a sentence`,
    ]);
  });

  it("lists the repository's files with git, so ignored build output isn't read", () => {
    const { ctx, fake } = setup({ "a.md": "notcho\n" }, { code: 0, stdout: "a.md\0" });
    fake.files.set(`${root}/build/x.pbxproj`, BRAND);
    fake.files.set(`${root}/`, BRAND); // the root folder, which the empty name after the last NUL would read
    expect(checkBrand(ctx)).toEqual([]);
    expect(fake.calls).toEqual([{ command: "git", args: ["ls-files", "-z"], cwd: root, capture: true }]);
  });

  it("checks only the files given, without asking git", () => {
    const { ctx, fake } = setup({ "a.md": BRAND, "b.md": "notcho" });
    expect(checkBrand(ctx, ["b.md"])).toEqual([]);
    expect(checkBrand(ctx, ["a.md"])).toHaveLength(1);
    expect(fake.calls).toEqual([]);
  });

  it("skips the allowlist, binary files and files that are gone", () => {
    const files = Object.fromEntries(BRAND_ALLOWLIST.map((path) => [path, BRAND]));
    const { ctx } = setup(
      { ...files, "snapshot.png": `\u0000${BRAND}` },
      { code: 0, stdout: [...Object.keys(files), "snapshot.png", "gone.md"].join("\0") },
    );
    expect(checkBrand(ctx)).toEqual([]);
  });

  it("allows only the gate's own source and test", () => {
    expect(BRAND_ALLOWLIST).toEqual(["tooling/gates/src/brand.ts", "tooling/gates/test/brand.test.ts"]);
  });

  it("fails when git can't list the files", () => {
    const { ctx } = setup({}, { code: 128 });
    expect(checkBrand(ctx)).toEqual(["could not list the repository's files (git ls-files)"]);
  });
});

describe("brandLinter", () => {
  it("matches every file", () => {
    expect(brandLinter.name).toBe("brand");
    expect(brandLinter.matches("anything/at/all.txt")).toBe(true);
  });

  it("runs only in a git repository", () => {
    expect(brandLinter.skipReason(setup({ ".git": "gitdir: x" }).ctx)).toBeNull();
    expect(brandLinter.skipReason(setup({}).ctx)).toBe("not a git repository");
  });

  it("logs each problem and fails, or passes", () => {
    const bad = setup({ "a.md": BRAND });
    expect(run(bad.ctx)).toEqual([false]);
    expect(bad.fake.logs).toEqual([`✗ a.md:1 writes “${BRAND}”: the brand is lowercase, “notcho”, even at the start of a sentence`]);
    const good = setup({ "a.md": "notcho" });
    expect(run(good.ctx, ["a.md"])).toEqual([true]);
    expect(good.fake.logs).toEqual([]);
  });

  it("has nothing to format", () => {
    expect(brandLinter.fix(setup({}).ctx)).toEqual([]);
  });
});
