import type { SocketHandlers, SocketPort, TimerPort } from "../src/client.ts";
import type { FramePort } from "../src/notch/animator.ts";

/** A socket the test drives: what the client sent, and the server's side of each connection. */
export class FakeSockets implements SocketPort {
  readonly connections: FakeConnection[] = [];

  connect(url: string, handlers: SocketHandlers) {
    const connection = new FakeConnection(url, handlers);
    this.connections.push(connection);
    return connection;
  }

  get last(): FakeConnection {
    const last = this.connections.at(-1);
    if (!last) throw new Error("no connection yet");
    return last;
  }
}

export class FakeConnection {
  readonly sent: unknown[] = [];
  closed = false;
  readonly url: string;
  private readonly handlers: SocketHandlers;

  constructor(url: string, handlers: SocketHandlers) {
    this.url = url;
    this.handlers = handlers;
  }

  send(text: string) {
    this.sent.push(JSON.parse(text));
  }

  close() {
    this.closed = true;
  }

  /** The server accepts the connection. */
  open() {
    this.handlers.open();
  }

  /** The server sends an envelope (or raw text). */
  receive(message: unknown) {
    this.handlers.message(typeof message === "string" ? message : JSON.stringify(message));
  }

  /** The connection drops. */
  drop() {
    this.handlers.close();
  }
}

/** Timers that fire only when the test says. */
export class FakeTimers implements TimerPort {
  readonly pending: { ms: number; run: () => void; cancelled: boolean }[] = [];

  after(ms: number, run: () => void) {
    const timer = { ms, run, cancelled: false };
    this.pending.push(timer);
    return () => {
      timer.cancelled = true;
    };
  }

  /** Runs the timers set so far; returns their delays. */
  fire(): number[] {
    const due = this.pending.splice(0).filter((t) => !t.cancelled);
    for (const timer of due) timer.run();
    return due.map((t) => t.ms);
  }
}

/** Animation frames the test steps through, at a fixed time step. */
export class FakeFrames implements FramePort {
  private waiting: ((time: number) => void) | undefined;
  time = 0;

  request(run: (time: number) => void) {
    this.waiting = run;
    return () => {
      this.waiting = undefined;
    };
  }

  get pending() {
    return this.waiting !== undefined;
  }

  /** Runs `count` frames `ms` apart, or until none is requested. */
  run(count: number, ms = 1000 / 60) {
    for (let i = 0; i < count && this.waiting; i++) {
      const run = this.waiting;
      this.waiting = undefined;
      this.time += ms;
      run(this.time);
    }
  }
}

/** The browser's prefers-reduced-motion query, which the test flips as the user would in System Settings. */
export class FakeMotionQuery {
  matches: boolean;
  private readonly listeners: ((event: { matches: boolean }) => void)[] = [];

  constructor(matches = false) {
    this.matches = matches;
  }

  addEventListener(type: string, listener: (event: { matches: boolean }) => void) {
    if (type === "change") this.listeners.push(listener);
  }

  set(matches: boolean) {
    this.matches = matches;
    for (const listener of this.listeners) listener({ matches });
  }
}
