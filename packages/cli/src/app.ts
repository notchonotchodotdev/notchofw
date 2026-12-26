import { join } from "node:path";
import type { Ports, Socket } from "./ports.ts";

const TITLE = "notcho dev";
const BUNDLE_ID = "dev.notchonotcho.notcho";
const APP = "notcho.app";
/** Where the app with `bundleId` writes its developer connection file (§13.4), under the user's home: sandboxed, then not. */
const developerFiles = (bundleId: string) => {
  const support = ["Library", "Application Support", bundleId, "developer.json"];
  return [["Library", "Containers", bundleId, "Data", ...support], support];
};
/** notcho.app's developer connection files. */
export const DEVELOPER_FILES: readonly (readonly string[])[] = developerFiles(BUNDLE_ID);
export const RESTART = "turn the developer connection off and on in notcho.app";
export const NOT_RUNNING = "notcho.app isn't running, or its developer connection is off (Settings → Developer)";
const BUSY =
  "notcho.app has too many developer sessions open (8 at most): quit another notcho dev --app, or disconnect one in Settings → Developer";
/** How long a load may wait for its answer: the session's first waits for the user to allow it (§13.4), unlike §14.2's 5 s. */
export const ANSWER_MS = 5 * 60_000;
/** The most bytes of JSON a `dev.load` to the app may be (§14.2: room for a package's 50 MiB, its images in base64); checked before sending, so the user hears the size rather than the app's `too-large`. */
export const MAX_MESSAGE_BYTES = 72 * 1024 * 1024;

/** The connection file of notcho.app, or of the app with `bundleId`, if it has written one. */
export function developerFile(ports: Ports, bundleId = BUNDLE_ID): string | undefined {
  const home = ports.env.HOME;
  return home === undefined
    ? undefined
    : developerFiles(bundleId)
        .map((parts) => join(home, ...parts))
        .find((path) => ports.exists(path));
}

/** A connection file's `{ port, token }`, or undefined when it isn't one. */
export function readConnection(text: string | undefined): { port: number; token: string } | undefined {
  let value: unknown;
  try {
    value = JSON.parse(text as string);
  } catch {
    return undefined;
  }
  const { port, token } = (typeof value === "object" && value !== null ? value : {}) as { port?: unknown; token?: unknown };
  const valid = Number.isInteger(port) && (port as number) >= 1 && (port as number) <= 65535 && typeof token === "string" && token !== "";
  return valid ? { port: port as number, token: token as string } : undefined;
}

/** Connects to notcho.app's developer connection, or says why it can't. */
export async function connectApp(ports: Ports): Promise<AppLink | undefined> {
  const fail = (why: string) => void ports.err(`${TITLE}: ${why}`);
  if (ports.platform !== "darwin")
    return fail(`--app needs notcho.app, which runs on macOS only: there is no app for ${ports.platform} yet`);
  const file = developerFile(ports);
  if (file === undefined) return fail(NOT_RUNNING);
  const opened = await openApp(ports, file);
  return typeof opened === "string" ? fail(opened) : new AppLink(opened, ports);
}

/** Opens a socket to the app with the port and token in its connection `file`, or says why it can't; `notcho doctor` uses it too. */
export async function openApp(ports: Ports, file: string): Promise<Socket | string> {
  const connection = readConnection(ports.readText(file));
  if (connection === undefined) return `${file} isn't a developer connection file: ${RESTART}`;
  const url = `ws://127.0.0.1:${connection.port}/developer?token=${encodeURIComponent(connection.token)}`;
  return (await ports.connect(url)) ?? turnedAway(await ports.upgradeStatus(url), file);
}

/** Why the app turned a socket away, by the status it answers the same request with (§13.4): 503 past its 8 sessions, else the token. */
function turnedAway(status: number | undefined, file: string): string {
  if (status === undefined) return NOT_RUNNING;
  if (status === 503) return BUSY;
  return `notcho.app refused the token in ${file}: it's stale; ${RESTART}`;
}

/** One session with notcho.app: `dev.load`s out, their answers and the session's close in (§13.4, §14.2). */
export class AppLink {
  private readonly socket: Socket;
  private readonly ports: Ports;
  /** The project, plugin id and timeout of each unanswered load, by request id. */
  private readonly loads = new Map<string, { project: string; plugin: string; cancel: () => void }>();
  /** The plugin ids sent, each of which the user allows on its own. */
  private readonly asked = new Set<string>();
  private requests = 0;
  private open = true;
  /** The app's name in what the session reports: notcho.app, or a standalone app's (`--standalone`). */
  private readonly name: string;

  constructor(socket: Socket, ports: Ports, name = APP) {
    this.socket = socket;
    this.ports = ports;
    this.name = name;
    socket.listen(
      (text) => this.heard(text),
      (reason) => this.ended(`${this.name} closed the connection (${reason || "it quit, or the connection dropped"})`),
    );
    socket.send(JSON.stringify({ v: 1, type: "hello", payload: { versions: [1] } }));
  }

  /** Sends a built plugin, as the dev host gets it (§16). */
  load(project: string, payload: { manifest: { id?: unknown } }): void {
    if (!this.open) return;
    const id = String(this.requests + 1);
    const text = JSON.stringify({ v: 1, id, type: "dev.load", payload });
    const bytes = Buffer.byteLength(text);
    if (bytes > MAX_MESSAGE_BYTES)
      return void this.ports.err(
        `${TITLE}: ${project} is too big to load into ${this.name}: ${bytes} bytes, over the ${MAX_MESSAGE_BYTES} a message may be`,
      );
    this.requests++;
    const plugin = String(payload.manifest.id);
    if (!this.asked.has(plugin)) this.ports.out(`${TITLE}: allow ${plugin} in ${this.name} (Settings → Developer) to load it there`);
    this.asked.add(plugin);
    const cancel = this.ports.after(ANSWER_MS, () => {
      this.ended(`${this.name} didn't answer in 5 minutes`);
      this.socket.close();
    });
    this.loads.set(id, { project, plugin, cancel });
    this.socket.send(text);
  }

  /** Ends the session from this side, which unloads what it loaded. */
  close(): void {
    if (!this.open) return;
    this.forget();
    this.socket.close();
  }

  private heard(text: string) {
    let message: { type?: unknown; id?: unknown; payload?: Record<string, unknown> };
    try {
      message = JSON.parse(text);
    } catch {
      return;
    }
    const { type, id, payload = {} } = message;
    if (type === "dev.load") {
      const load = this.answered(String(id));
      if (load !== undefined) this.ports.out(`${TITLE}: loaded ${load.plugin} into ${this.name} from ${load.project}`);
    } else if (type === "error") {
      const load = this.answered(String(payload.requestId));
      if (load === undefined) this.ports.err(`${TITLE}: ${this.name} refused a message: ${payload.message}`);
      else this.ports.err(`${TITLE}: ${load.project} didn't load in ${this.name}: ${payload.message}`);
    } else this.reported(type, payload);
  }

  /** What the app says about a plugin this session loaded (§13.4): it started or stopped, a console line or an error. */
  private reported(type: unknown, { plugin, version, level, message }: Record<string, unknown>) {
    if (type === "plugin.loaded") this.ports.out(`${TITLE}: ${plugin} ${version} started in ${this.name}`);
    else if (type === "plugin.unloaded") this.ports.out(`${TITLE}: ${plugin} stopped in ${this.name}`);
    else if (type === "plugin.error") this.ports.err(`${TITLE}: ${plugin} failed in ${this.name}: ${message}`);
    else if (type === "plugin.log") {
      const line = `${TITLE}: [${this.name}] ${plugin} ${level}: ${message}`;
      if (level === "warn" || level === "error") this.ports.err(line);
      else this.ports.out(line);
    }
  }

  private answered(id: string) {
    const load = this.loads.get(id);
    load?.cancel();
    this.loads.delete(id);
    return load;
  }

  private ended(why: string) {
    if (!this.open) return;
    this.forget();
    this.ports.err(`${TITLE}: ${why}; the simulator keeps running`);
  }

  private forget() {
    this.open = false;
    for (const { cancel } of this.loads.values()) cancel();
  }
}
