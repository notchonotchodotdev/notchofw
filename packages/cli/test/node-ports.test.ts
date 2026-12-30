import { createHash } from "node:crypto";
import { chmodSync, mkdirSync, mkdtempSync, readlinkSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer as createHttpServer, type IncomingMessage } from "node:http";
import { createServer, type Socket as NetSocket } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  changedPath,
  createNodePorts,
  entryKind,
  exitStatus,
  ignoreClosedInput,
  readKeys,
  requestTimeout,
  typescriptLibDir,
} from "../src/node-ports.ts";

const repo = fileURLToPath(new URL("../../..", import.meta.url));

describe("node ports", () => {
  afterEach(() => vi.restoreAllMocks());

  it("reads the working directory and checks files, including paths with spaces", () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      writeFileSync(join(dir, "notcho.json"), "{}");
      const ports = createNodePorts("9.9.9");
      expect(ports.cwd).toBe(process.cwd());
      expect(ports.version).toBe("9.9.9");
      expect(ports.exists(join(dir, "notcho.json"))).toBe(true);
      expect(ports.exists(join(dir, "missing.json"))).toBe(false);
      expect(ports.readText(join(dir, "notcho.json"))).toBe("{}");
      expect(ports.readText(join(dir, "missing.json"))).toBeUndefined();
      expect(() => ports.readText(dir)).toThrow(/EISDIR/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("writes files and runs programs in a folder with spaces, passing arguments as they are", async () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      const ports = createNodePorts("1.0.0");
      ports.writeText(join(dir, "out.json"), "{ }");
      expect(ports.readText(join(dir, "out.json"))).toBe("{ }");
      const script = "console.log(process.cwd(), process.argv[1]); console.error('oops'); process.exit(3)";
      const result = await ports.run(process.execPath, ["-e", script, "an argument"], dir);
      expect(result).toEqual({ code: 3, stdout: `${realpathSync(dir)} an argument\n`, stderr: "oops\n" });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("makes a new temporary folder on each call, with spaces in its name, and removes folders whole", () => {
    const ports = createNodePorts("1.0.0");
    const one = ports.makeTempDir("notcho fixtures ");
    const two = ports.makeTempDir("notcho fixtures ");
    try {
      expect(one).not.toBe(two);
      expect(one.startsWith(join(tmpdir(), "notcho fixtures "))).toBe(true);
      ports.writeText(join(one, "compact", "index.js"), "x");
      ports.remove(one);
      expect(ports.exists(one)).toBe(false);
      expect(ports.exists(two)).toBe(true);
      // Removing what is already gone is fine.
      ports.remove(one);
    } finally {
      rmSync(two, { recursive: true, force: true });
    }
  });

  it("reads and writes bytes and lists folders, in a folder with spaces", () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      const ports = createNodePorts("1.0.0");
      ports.writeBytes(join(dir, "a b.png"), new Uint8Array([0, 255]));
      mkdirSync(join(dir, "icons"));
      expect(ports.readBytes(join(dir, "a b.png"))).toEqual(new Uint8Array([0, 255]));
      expect(ports.readBytes(join(dir, "missing.png"))).toBeUndefined();
      expect(() => ports.readBytes(dir)).toThrow(/EISDIR/);
      expect(ports.list(dir).sort((a, b) => a.name.localeCompare(b.name))).toEqual([
        { name: "a b.png", kind: "file" },
        { name: "icons", kind: "directory" },
      ]);
      expect(ports.list(join(dir, "missing"))).toEqual([]);
      expect(() => ports.list(join(dir, "a b.png"))).toThrow(/ENOTDIR/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("tells symlinks and other entries from files and folders, without following links", () => {
    // Fake entries: creating a symlink needs extra rights on Windows, and every platform's CI checks coverage.
    const entry = (kind: "file" | "dir" | "link" | "") => ({
      isSymbolicLink: () => kind === "link",
      isDirectory: () => kind === "dir",
      isFile: () => kind === "file",
    });
    expect([entry("file"), entry("dir"), entry("link"), entry("")].map(entryKind)).toEqual(["file", "directory", "symlink", "other"]);
  });

  it("reports a missing program as exit code 127 and a killed one as a failure", async () => {
    const ports = createNodePorts("1.0.0");
    expect(await ports.run("notcho-no-such-program", [], tmpdir())).toEqual({ code: 127, stdout: "", stderr: "" });
    const killed = await ports.run(process.execPath, ["-e", "process.kill(process.pid, 'SIGTERM')"], tmpdir());
    expect(killed.code).toBe(1);
  });

  it("counts a process with no exit status (killed by a signal) as a failure", () => {
    // Windows reports a signal kill as an exit code, so this branch can't be reached by killing a process there.
    expect(exitStatus(null)).toBe(1);
    expect(exitStatus(0)).toBe(0);
    expect(exitStatus(3)).toBe(3);
  });

  it("ignores a write error on a child's closed stdin; the child's exit reports why", () => {
    // Whether the real pipe raises EPIPE depends on timing, so the handler is tested directly.
    expect(() => ignoreClosedInput()).not.toThrow();
  });

  it("writes lines to stdout and stderr", () => {
    const stdout = vi.spyOn(process.stdout, "write").mockReturnValue(true);
    const stderr = vi.spyOn(process.stderr, "write").mockReturnValue(true);
    const ports = createNodePorts("1.0.0");
    ports.out("hello");
    ports.err("oops");
    expect(stdout).toHaveBeenCalledWith("hello\n");
    expect(stderr).toHaveBeenCalledWith("oops\n");
  });

  it("knows the environment and the platform", () => {
    const ports = createNodePorts("1.0.0");
    expect(ports.env).toBe(process.env);
    expect(ports.platform).toBe(process.platform);
  });

  it("reads a terminal's keys in raw mode until stopped, and nothing from input that isn't one", () => {
    const calls: unknown[][] = [];
    let listener: ((chunk: string) => void) | undefined;
    const input = {
      isTTY: true,
      setRawMode: (raw: boolean) => calls.push(["raw", raw]),
      setEncoding: (encoding: string) => calls.push(["encoding", encoding]),
      on: (event: string, read: (chunk: string) => void) => {
        if (event === "data") listener = read;
      },
      off: (event: string, read: (chunk: string) => void) => calls.push(["off", event, read === listener]),
      resume: () => calls.push(["resume"]),
      pause: () => calls.push(["pause"]),
    };
    const keys: string[] = [];
    const stop = readKeys(input, (key) => keys.push(key));
    listener?.("rR\u0003");
    expect(keys).toEqual(["r", "R", "\u0003"]);
    stop?.();
    expect(calls).toEqual([["raw", true], ["encoding", "utf8"], ["resume"], ["off", "data", true], ["raw", false], ["pause"]]);
    expect(readKeys({ ...input, isTTY: false }, () => {})).toBeUndefined();
    const { isTTY: _, ...noTTY } = input;
    expect(readKeys(noTTY, () => {})).toBeUndefined();
    // Under the test runner, standard input isn't a terminal.
    expect(createNodePorts("1.0.0").keys(() => {})).toBeUndefined();
    const ports = createNodePorts("1.0.0");
    const before = ports.now();
    expect(ports.now()).toBeGreaterThanOrEqual(before);
  });

  it("runs a program on the CLI's own stdio and resolves with its exit code", async () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      const ports = createNodePorts("1.0.0");
      const script = "require('fs').writeFileSync('ran here', process.argv[1]); process.exit(4)";
      expect(await ports.exec(process.execPath, ["-e", script, "an argument"], dir)).toBe(4);
      expect(ports.readText(join(dir, "ran here"))).toBe("an argument");
      const withEnv = "require('fs').writeFileSync('env', process.env.NOTCHO_TEST_VAR + ' ' + typeof process.env.PATH)";
      expect(await ports.exec(process.execPath, ["-e", withEnv], dir, { NOTCHO_TEST_VAR: "given" })).toBe(0);
      expect(ports.readText(join(dir, "env"))).toBe("given string");
      expect(await ports.exec("notcho-no-such-program", [], dir)).toBe(127);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("talks to a program over stdio, line by line, until it exits", async () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      const ports = createNodePorts("1.0.0");
      const script =
        "process.stdin.on('data', (d) => process.stdout.write(String(d).toUpperCase())); process.stdin.on('end', () => process.exit(5))";
      const child = ports.spawn(process.execPath, ["-e", script], dir);
      const lines: string[] = [];
      const exited = new Promise<number>((resolve) => child.listen((line) => lines.push(line), resolve));
      child.send("hello there");
      await vi.waitFor(() => expect(lines).toEqual(["HELLO THERE"]), { timeout: 10_000 });
      child.close();
      expect(await exited).toBe(5);

      const env = ports.spawn(process.execPath, ["-e", "console.log(process.env.NOTCHO_TEST_VAR, typeof process.env.PATH)"], dir, {
        NOTCHO_TEST_VAR: "given",
      });
      const said: string[] = [];
      await new Promise<number>((resolve) => env.listen((line) => said.push(line), resolve));
      expect(said).toEqual(["given string"]);

      // A program that can't start reports one exit, 127, though Node then also closes it (T-1215 F7).
      const missing = ports.spawn("notcho-no-such-program", [], dir);
      missing.send("ignored");
      const exits: number[] = [];
      missing.listen(
        () => {},
        (code) => exits.push(code),
      );
      await vi.waitFor(() => expect(exits).toEqual([127]), { timeout: 10_000 });
      await new Promise((resolve) => setTimeout(resolve, 200));
      expect(exits).toEqual([127]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);

  it("watches a folder's tree, reporting changed paths with forward slashes, until stopped", async () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      mkdirSync(join(dir, "src dir"));
      const ports = createNodePorts("1.0.0");
      const changes: string[] = [];
      const stop = ports.watch(dir, (path) => changes.push(path));
      // A watcher may start reporting a moment after it is made, and macOS's fseventsd falls tens of seconds behind on a busy
      // Mac (NOT-555), so the file is written until a change is seen.
      let n = 0;
      await vi.waitFor(
        () => {
          writeFileSync(join(dir, "src dir", "a.ts"), String(n++));
          expect(changes).toContain("src dir/a.ts");
        },
        { timeout: 90_000, interval: 100 },
      );
      stop();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 120_000);

  it("names a changed path with forward slashes, or none when the platform doesn't say", () => {
    // Windows reports backslashes, and some platforms no name at all; every CI checks coverage.
    expect(changedPath(join("src", "a.ts"))).toBe("src/a.ts");
    expect(changedPath("src\\ui\\b.ts")).toBe("src/ui/b.ts");
    expect(changedPath(null)).toBe("");
  });

  it("finds installed packages from the CLI's own location", () => {
    const ports = createNodePorts("1.0.0");
    expect(ports.resolvePackage("semver")).toMatch(/semver$/);
    expect(ports.resolvePackage("@notcho/cli-not-a-platform")).toBeUndefined();
    expect(ports.arch).toBe(process.arch);
  });

  it("opens a WebSocket without an Origin, carries text both ways and hears the close reason", async () => {
    const server = await webSocketServer();
    const ports = createNodePorts("1.0.0");
    const socket = await ports.connect(`ws://127.0.0.1:${server.port}/developer?token=a%2Bb`);
    if (socket === undefined) throw new Error("didn't open");
    const request = await server.request;
    expect(request.url).toBe("/developer?token=a%2Bb");
    expect(request.headers.origin).toBeUndefined();
    const heard: string[] = [];
    const closed = new Promise<string>((resolve) => socket.listen((text) => heard.push(text), resolve));
    socket.send("ping");
    expect(await server.received).toBe("ping");
    server.reply("pong");
    server.end("denied");
    expect(await closed).toBe("denied");
    expect(heard).toEqual(["pong"]);
    server.close();
  });

  it("closes a WebSocket it opened", async () => {
    const server = await webSocketServer();
    const socket = await createNodePorts("1.0.0").connect(`ws://127.0.0.1:${server.port}/`);
    socket?.close();
    // The client's close frame: opcode 8.
    expect(await server.opcode).toBe(8);
    server.close();
  });

  it("opens no WebSocket where the server rejects it or nothing listens", async () => {
    const server = createHttpServer();
    server.on("upgrade", (_, socket: NetSocket) => socket.end("HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\n\r\n"));
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const { port } = server.address() as { port: number };
    const ports = createNodePorts("1.0.0");
    expect(await ports.connect(`ws://127.0.0.1:${port}/developer?token=stale`)).toBeUndefined();
    await new Promise((resolve) => server.close(resolve));
    expect(await ports.connect(`ws://127.0.0.1:${port}/developer?token=stale`)).toBeUndefined();
  });

  it("reads the status a WebSocket upgrade is answered with, or none when nothing answers in time", async () => {
    const requests: string[] = [];
    const sockets: NetSocket[] = [];
    const serve = async (answer: (socket: NetSocket) => void) => {
      const server = createServer((socket) => {
        sockets.push(socket);
        socket.once("data", (head) => {
          requests.push(String(head));
          answer(socket);
        });
      });
      await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
      return { server, port: (server.address() as { port: number }).port };
    };
    const ports = createNodePorts("1.0.0");
    const busy = await serve((socket) => socket.end("HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n"));
    expect(await ports.upgradeStatus(`ws://127.0.0.1:${busy.port}/developer?token=a%2Bb`)).toBe(503);
    expect(requests[0]).toMatch(new RegExp(`^GET /developer\\?token=a%2Bb HTTP/1.1\r\nHost: 127.0.0.1:${busy.port}\r\n`));
    expect(requests[0]).toMatch(
      /\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: [A-Za-z0-9+/]{22}==\r\n\r\n$/,
    );
    const open = await serve((socket) => socket.write("HTTP/1.1 101 Switching Protocols\r\n\r\n"));
    expect(await ports.upgradeStatus(`ws://127.0.0.1:${open.port}/`)).toBe(101);
    // Not HTTP, even with a status line further on.
    const other = await serve((socket) => socket.end("SSH-2.0-OpenSSH HTTP/1.1 200 OK\r\n"));
    expect(await ports.upgradeStatus(`ws://127.0.0.1:${other.port}/`)).toBeUndefined();
    const silent = await serve(() => {});
    expect(await ports.upgradeStatus(`ws://127.0.0.1:${silent.port}/`)).toBeUndefined();
    // Drops the sockets left open, the 101 one and the silent one.
    for (const socket of sockets) socket.destroy();
    await Promise.all([busy, open, other, silent].map(({ server }) => new Promise((resolve) => server.close(resolve))));
    expect(await ports.upgradeStatus(`ws://127.0.0.1:${busy.port}/`)).toBeUndefined();
  }, 30_000);

  it("sends an HTTP request and reads the answer, or none when nothing answers", async () => {
    const seen: { method: string | undefined; url: string | undefined; header: string | string[] | undefined; body: string }[] = [];
    const server = createHttpServer((request, response) => {
      let body = "";
      request.on("data", (chunk) => (body += chunk));
      request.on("end", () => {
        seen.push({ method: request.method, url: request.url, header: request.headers["x-notcho"], body });
        response.writeHead(400, { "content-type": "application/json" }).end('{"error":"slow_down"}');
      });
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const { port } = server.address() as { port: number };
    const ports = createNodePorts("1.0.0");
    const url = `http://127.0.0.1:${port}/v1/auth/token?x=1`;
    expect(await ports.request(url, { method: "POST", headers: { "x-notcho": "yes" }, body: "a=b" })).toEqual({
      status: 400,
      body: '{"error":"slow_down"}',
    });
    // Bytes go as they are: a package upload.
    expect((await ports.request(url, { method: "PUT", headers: {}, body: new Uint8Array([104, 105]) }))?.status).toBe(400);
    expect(seen).toEqual([
      { method: "POST", url: "/v1/auth/token?x=1", header: "yes", body: "a=b" },
      { method: "PUT", url: "/v1/auth/token?x=1", header: undefined, body: "hi" },
    ]);
    await new Promise((resolve) => server.close(resolve));
    expect(await ports.request(url, { method: "POST", headers: {} })).toBeUndefined();
  });

  it("downloads a URL's bytes as they are, or none when nothing answers", async () => {
    const server = createHttpServer((request, response) => {
      response.writeHead(request.url === "/p/a.notchoplugin" ? 200 : 404).end(Buffer.from([0xff, 0, 0x80]));
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const { port } = server.address() as { port: number };
    const ports = createNodePorts("1.0.0");
    const base = `http://127.0.0.1:${port}`;
    expect(await ports.download(`${base}/p/a.notchoplugin`)).toEqual({ status: 200, bytes: new Uint8Array([0xff, 0, 0x80]) });
    expect((await ports.download(`${base}/missing`))?.status).toBe(404);
    await new Promise((resolve) => server.close(resolve));
    expect(await ports.download(`${base}/p/a.notchoplugin`)).toBeUndefined();
  });

  it("gives an API call 30 s and an upload a second more for each 64 KB it sends", () => {
    expect(requestTimeout(undefined)).toBe(30_000);
    expect(requestTimeout("a".repeat(1_000_000))).toBe(30_000);
    expect(requestTimeout(new Uint8Array(0))).toBe(30_000);
    expect(requestTimeout(new Uint8Array(64 * 1024))).toBe(31_000);
    // 64 KB/s at the slowest: a 200 MB app build gets about 53 minutes.
    expect(requestTimeout(new Uint8Array(2 * 1024 * 1024))).toBe(30_000 + 32_000);
  });

  it("fires a timer once unless it is cancelled", () => {
    vi.useFakeTimers();
    try {
      const ports = createNodePorts("1.0.0");
      const fired: string[] = [];
      ports.after(100, () => fired.push("kept"));
      const cancel = ports.after(100, () => fired.push("cancelled"));
      cancel();
      vi.advanceTimersByTime(99);
      expect(fired).toEqual([]);
      vi.advanceTimersByTime(1);
      expect(fired).toEqual(["kept"]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("resolves when the user presses Ctrl-C", async () => {
    const once = vi.spyOn(process, "once").mockImplementation(((event: string, listener: () => void) => {
      expect(event).toBe("SIGINT");
      listener();
      return process;
    }) as typeof process.once);
    await createNodePorts("1.0.0").interrupted();
    expect(once).toHaveBeenCalledTimes(1);
  });

  it("copies a folder whole, keeping the executable bit, and makes the folders written bytes go in", () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      const ports = createNodePorts("1.0.0");
      ports.writeBytes(join(dir, "a b.app", "Contents", "MacOS", "a b"), new Uint8Array([1]));
      chmodSync(join(dir, "a b.app", "Contents", "MacOS", "a b"), 0o755);
      ports.copy(join(dir, "a b.app"), join(dir, "out dir", "c.app"));
      expect(ports.readBytes(join(dir, "out dir", "c.app", "Contents", "MacOS", "a b"))).toEqual(new Uint8Array([1]));
      if (process.platform !== "win32")
        expect(statSync(join(dir, "out dir", "c.app", "Contents", "MacOS", "a b")).mode & 0o111).toBe(0o111);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("makes a relative symlink and the folders it goes in", () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      const ports = createNodePorts("1.0.0");
      ports.writeText(join(dir, "a b.framework", "Versions", "B", "a b"), "x");
      try {
        ports.link("B", join(dir, "a b.framework", "Versions", "Current"));
        ports.link("../a b.framework/Versions/Current/a b", join(dir, "new dir", "a b"));
      } catch (error) {
        // Windows makes symlinks only with Developer Mode on.
        if (process.platform === "win32") return;
        throw error;
      }
      expect(readlinkSync(join(dir, "a b.framework", "Versions", "Current"))).toBe("B");
      expect(ports.readText(join(dir, "new dir", "a b"))).toBe("x");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("creates the folders a written file goes in", () => {
    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      createNodePorts("1.0.0").writeText(join(dir, "new dir", "deeper", "a.d.ts"), "x");
      expect(createNodePorts("1.0.0").readText(join(dir, "new dir", "deeper", "a.d.ts"))).toBe("x");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("reads the lib files of the TypeScript a project has: TypeScript 7's beside its compiler, older ones in lib/", async () => {
    const read = await createNodePorts("1.0.0").typescriptLib(join(repo, "packages", "cli"));
    expect(read?.("lib.es5.d.ts")).toContain("interface Array<T>");

    const dir = mkdtempSync(join(tmpdir(), "notcho cli "));
    try {
      const typescript = join(dir, "node_modules", "typescript");
      mkdirSync(join(typescript, "lib"), { recursive: true });
      writeFileSync(join(typescript, "package.json"), JSON.stringify({ name: "typescript", version: "5.9.0" }));
      writeFileSync(join(typescript, "lib", "lib.es5.d.ts"), "interface Old {}");
      expect(await typescriptLibDir(dir)).toBe(join(realpathSync(typescript), "lib"));
      expect(await createNodePorts("1.0.0").typescriptLib(join(tmpdir(), "no typescript here"))).toBeUndefined();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

/** A one-connection WebSocket server on loopback, for short unmasked frames out and short masked frames in. */
async function webSocketServer() {
  let accepted: (request: IncomingMessage) => void = () => {};
  let frame: (data: Buffer) => void = () => {};
  const request = new Promise<IncomingMessage>((resolve) => (accepted = resolve));
  const first = new Promise<Buffer>((resolve) => (frame = resolve));
  let client: NetSocket | undefined;
  const server = createHttpServer();
  server.on("upgrade", (req: IncomingMessage, socket: NetSocket) => {
    client = socket;
    const accept = createHash("sha1").update(`${req.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.write(
      `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`,
    );
    socket.once("data", frame);
    accepted(req);
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const send = (opcode: number, data: Buffer) => client?.write(Buffer.concat([Buffer.from([0x80 | opcode, data.length]), data]));
  return {
    port: (server.address() as { port: number }).port,
    request,
    opcode: first.then((data) => (data[0] as number) & 0x0f),
    received: first.then((data) => {
      const mask = data.subarray(2, 6);
      return Buffer.from(data.subarray(6, 6 + ((data[1] as number) & 0x7f)).map((byte, i) => byte ^ (mask[i % 4] as number))).toString();
    }),
    reply: (text: string) => send(1, Buffer.from(text)),
    end(reason: string) {
      send(8, Buffer.concat([Buffer.from([0x03, 0xe8]), Buffer.from(reason)]));
      client?.end();
    },
    close: () => {
      client?.destroy();
      server.close();
    },
  };
}
