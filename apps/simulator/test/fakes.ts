import type { SocketHandlers, SocketPort, TimerPort } from "../src/client.ts";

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
