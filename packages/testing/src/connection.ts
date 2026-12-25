import type { HostProcess } from "./ports.ts";
import type { ErrorPayload, PluginError, PluginLog, RenderFrame, StateFrame } from "./protocol.ts";

/** An alert a plugin asked for with `notch.expand` (§9.4): shown, queued or refused alike. */
export interface Alert {
  plugin: string;
  /** In ms; `null` for the default. */
  duration: number | null;
}

interface Envelope {
  v: 1;
  id?: string;
  type: string;
  payload: unknown;
}

interface Waiting {
  resolve(): void;
  reject(error: Error): void;
}

/** The test's end of a test host session (spec §14.2, §17): requests, and what the host streams back. */
export class Connection {
  readonly frames: RenderFrame[] = [];
  readonly states: StateFrame[] = [];
  readonly errors: PluginError[] = [];
  readonly logs: PluginLog[] = [];
  readonly alerts: Alert[] = [];
  /** The clipboard's text, as the test set it or a plugin last wrote it. */
  clipboard: string | null = null;
  private readonly waiting = new Map<string, Waiting>();
  private lastId = 0;
  private exit: Error | undefined;
  private readonly exited: Promise<number>;
  private readonly host: HostProcess;

  constructor(host: HostProcess) {
    this.host = host;
    this.exited = new Promise((resolve) =>
      host.listen(
        (line) => this.receive(line),
        (code, stderr) => {
          // The reason on the first line, so each test's failure shows it.
          const reason = stderr.trim();
          this.exit = new Error(`The test host exited with code ${code}${reason === "" ? "." : `: ${reason}`}`);
          this.rejectAll(this.exit);
          resolve(code);
        },
      ),
    );
  }

  /** Sends a request; resolves once the host has answered it, after its effects settled. */
  request(type: string, payload: unknown): Promise<void> {
    if (this.exit) return Promise.reject(this.exit);
    const id = String(++this.lastId);
    const answered = new Promise<void>((resolve, reject) => this.waiting.set(id, { resolve, reject }));
    this.host.send(JSON.stringify({ v: 1, id, type, payload } satisfies Envelope));
    return answered;
  }

  /** Closes the session; resolves with the host's exit code. */
  close(): Promise<number> {
    this.host.close();
    return this.exited;
  }

  private receive(line: string) {
    let message: Envelope;
    try {
      message = JSON.parse(line) as Envelope;
    } catch {
      return; // not a message: the host only writes envelopes on stdout
    }
    if (message?.v !== 1) return; // a protocol version this package doesn't speak
    switch (message.type) {
      case "render.frame":
        this.frames.push(message.payload as RenderFrame);
        break;
      case "state.frame":
        this.states.push(message.payload as StateFrame);
        break;
      case "plugin.error":
        this.errors.push(message.payload as PluginError);
        break;
      case "plugin.log":
        this.logs.push(message.payload as PluginLog);
        break;
      case "test.alert":
        this.alerts.push(message.payload as Alert);
        break;
      case "test.clipboard":
        this.clipboard = (message.payload as { text: string }).text;
        break;
      case "error": {
        const { code, message: text, requestId } = message.payload as ErrorPayload;
        const error = new Error(`${code}: ${text}`);
        if (requestId === undefined) this.rejectAll(error);
        else this.settle(requestId, (w) => w.reject(error));
        break;
      }
      default:
        this.settle(message.id, (w) => w.resolve());
    }
  }

  private settle(id: string | undefined, how: (waiting: Waiting) => void) {
    // Ids start at "1", so "" is never waiting.
    const key = id ?? "";
    const waiting = this.waiting.get(key);
    if (!waiting) return;
    this.waiting.delete(key);
    how(waiting);
  }

  private rejectAll(error: Error) {
    for (const waiting of this.waiting.values()) waiting.reject(error);
    this.waiting.clear();
  }
}
