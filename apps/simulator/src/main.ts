// The simulator page's composition root: wires the browser's socket, timers, animation frames, clock and locale into
// the client, the store and the page. The logic lives in the modules it wires, which are tested with fakes.
import { Client, type SocketPort, type TimerPort } from "./client.ts";
import { osOf } from "./controls.ts";
import type { FramePort } from "./notch/animator.ts";
import { Page } from "./page.ts";
import { Store } from "./store.ts";

const sockets: SocketPort = {
  connect(url, handlers) {
    const socket = new WebSocket(url);
    socket.onopen = () => handlers.open();
    socket.onmessage = (event) => typeof event.data === "string" && handlers.message(event.data);
    socket.onclose = () => handlers.close();
    return socket;
  },
};
const timers: TimerPort = {
  after(ms, run) {
    const timer = setTimeout(run, ms);
    return () => clearTimeout(timer);
  },
};
const frames: FramePort = {
  request(run) {
    const frame = requestAnimationFrame(run);
    return () => cancelAnimationFrame(frame);
  },
};

const store = new Store(Date.now);
const token = new URLSearchParams(location.search).get("token");
const url = `ws://${location.host}/ws?token=${encodeURIComponent(token ?? "")}`;
const client = new Client(url, { sockets, timers }, store);
const root = document.getElementById("simulator") as HTMLElement;
const locale = { locale: navigator.language };
new Page(root, store, {
  send: (event) => client.send(event),
  setting: (key, value) => client.setting(key, value),
  platform: (platform) => client.platform(platform),
  reload: (restart) => client.reload(restart),
  os: osOf(navigator.userAgent),
  languages: navigator.languages,
  reducedMotion: matchMedia("(prefers-reduced-motion: reduce)"),
  grant: (plugin, granted) => client.grant(plugin, granted),
  edit: (plugin, key, value) => client.edit(plugin, key, value),
  timers,
  frames,
  now: Date.now,
  locale,
});
if (token) client.start();
else store.setConnection("unreachable");
