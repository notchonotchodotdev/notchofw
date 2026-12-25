import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, describe, expect, it } from "vitest";
import { exitStatus, ignoreClosedInput, nodePorts } from "../src/node-ports.ts";

const dir = mkdtempSync(join(tmpdir(), "notcho test ports "));
afterAll(() => rmSync(dir, { recursive: true, force: true }));
const ports = nodePorts();

/** Runs `script` with this Node as a host process. */
const node = (script: string) => ports.spawn(process.execPath, ["-e", script]);

describe("nodePorts", () => {
  it("ignores a write error on the host's closed stdin; the host's exit reports why", () => {
    // Whether the real pipe raises EPIPE depends on timing, so the handler is tested directly.
    expect(() => ignoreClosedInput()).not.toThrow();
  });

  it("finds a package as a project imports it, and runs the notcho command with the current runtime", () => {
    const project = mkdtempSync(join(tmpdir(), "notcho plugin "));
    const cli = join(project, "node_modules", "@notcho", "cli");
    mkdirSync(cli, { recursive: true });
    writeFileSync(join(cli, "package.json"), "{}");
    expect(realpathSync(nodePorts().resolvePackage("@notcho/cli", project) as string)).toBe(realpathSync(cli));
    expect(nodePorts().resolvePackage("@notcho/no-such-package", project)).toBeUndefined();
    rmSync(project, { recursive: true });
    expect(nodePorts().runtime).toBe(process.execPath);
  });

  it("reads files and tells missing ones apart", () => {
    const file = join(dir, "a file.txt");
    writeFileSync(file, "hi");
    expect(ports.readText(file)).toBe("hi");
    expect(ports.exists(file)).toBe(true);
    expect(ports.readText(join(dir, "missing"))).toBeUndefined();
    expect(ports.exists(join(dir, "missing"))).toBe(false);
  });

  it("rethrows a read error other than a missing file", () => {
    expect(() => ports.readText(dir)).toThrow();
  });

  it("lists a folder's names, none for a missing folder, and rethrows other errors", () => {
    const folder = join(dir, "a folder");
    mkdirSync(folder);
    writeFileSync(join(folder, "en.json"), "{}");
    expect(ports.list(folder)).toEqual(["en.json"]);
    expect(ports.list(join(dir, "missing"))).toEqual([]);
    expect(() => ports.list(join(folder, "en.json"))).toThrow();
  });

  it("runs a program in a folder with spaces and captures its output", async () => {
    const result = await ports.run(
      process.execPath,
      ["-e", "process.stdout.write(process.cwd()); process.stderr.write('e'); process.exit(3)"],
      dir,
    );
    expect(result).toEqual({ code: 3, stdout: expect.stringContaining("notcho test ports"), stderr: "e" });
  });

  it("reports a program that isn't there as code 127", async () => {
    expect((await ports.run(join(dir, "no such program"), [], dir)).code).toBe(127);
  });

  it("talks to a host process line by line, and sees it exit when its input closes", async () => {
    const host = node(
      "let b='';process.stdin.on('data',d=>{b+=d;let i;while((i=b.indexOf('\\n'))>=0){process.stdout.write('got '+b.slice(0,i)+'\\n');b=b.slice(i+1);}});process.stdin.on('end',()=>{process.stderr.write('bye');process.stdout.write('a\\nb');});",
    );
    const lines: string[] = [];
    const exited = new Promise<[number, string]>((resolve) =>
      host.listen(
        (line) => lines.push(line),
        (code, stderr) => resolve([code, stderr]),
      ),
    );
    host.send("one");
    host.send("two");
    host.close();
    expect(await exited).toEqual([0, "bye"]);
    expect(lines).toEqual(["got one", "got two", "a", "b"]);
  }, 30_000);

  it("reports a host that can't start as code 127", async () => {
    const host = ports.spawn(join(dir, "no such host"), []);
    const [code, stderr] = await new Promise<[number, string]>((resolve) =>
      host.listen(
        () => {},
        (c, s) => resolve([c, s]),
      ),
    );
    expect(code).toBe(127);
    expect(stderr).toContain("no such host");
    host.send("ignored after the host failed");
  });

  it("counts a process killed by a signal as failed", () => {
    expect(exitStatus(null)).toBe(1);
    expect(exitStatus(0)).toBe(0);
  });

  it("reads the environment", () => {
    expect(ports.env).toBe(process.env);
  });
});
