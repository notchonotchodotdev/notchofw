// Runs a plugin bundle under Node the way the sandbox's bridge does (spec §13.2) and prints, as JSON, what each step
// of a steps file got: `node node-host.ts <bundle.js> <steps.json>`. The sandbox's parity test
// (crates/notcho-sandbox/tests/sdk_parity.rs) drives QuickJS through the same steps and compares the two.
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
type Sent = { render: Json } | { call: string; args: Json };
type Step =
  | { call: string; args: Json[] }
  | { press: string }
  | { reply: { ok: Json } | { error: { name: string; message: string } } }
  | { wait: number };
type Reply = { resolve(value: Json): void; reject(error: Error): void };
type Definition = Record<string, ((...args: Json[]) => unknown) | undefined>;

const WAIT_MS = 10_000;
const [bundle, stepsFile] = process.argv.slice(2) as [string, string];
const definition = ((await import(pathToFileURL(bundle).href)) as { default: Definition }).default;
const steps = JSON.parse(readFileSync(stepsFile, "utf8")) as Step[];

const sent: Sent[] = [];
const waiting: Reply[] = [];
let lastFrame: Json = null;
// The bridge sends JSON snapshots, so a frame is copied when sent.
const snapshot = (value: unknown) => JSON.parse(JSON.stringify(value) ?? "null") as Json;
const bridge = {
  render(frame: unknown) {
    lastFrame = snapshot(frame);
    sent.push({ render: lastFrame });
  },
  call(api: string, args: unknown) {
    sent.push({ call: api, args: snapshot(args) });
    return new Promise((resolve, reject) => waiting.push({ resolve, reject }));
  },
};

/** The `onPress` id of the button labelled `label` in the last frame, and that frame's revision. */
function press(label: string): Json {
  const find = (node: Json): Json | undefined => {
    if (node === null || typeof node !== "object" || Array.isArray(node)) return undefined;
    const props = node.props as Record<string, Json> | undefined;
    if (node.type === "Button" && props?.label === label) return (node.handlers as Record<string, Json>).onPress;
    return ((node.children as Json[] | undefined) ?? []).map(find).find((id) => id !== undefined);
  };
  const frame = lastFrame as { revision: Json; slots: Record<string, Json> };
  return { revision: frame.revision, handler: find(frame.slots.expanded ?? null) ?? null, value: null };
}

async function take(count: number): Promise<Sent[]> {
  const deadline = Date.now() + WAIT_MS;
  while (sent.length < count) {
    if (Date.now() > deadline) throw new Error(`waited ${WAIT_MS} ms for ${count} message(s), got ${sent.length}`);
    await new Promise((resolve) => setTimeout(resolve, 1));
  }
  return sent.splice(0, count);
}

async function run(method: string, args: Json[]) {
  // As in the sandbox, onLoad's load info also gets the bridge.
  if (method === "onLoad") Object.assign(args[0] as object, bridge);
  const answer = snapshot(await definition[method]?.(...args));
  return { answer, sent: sent.splice(0) };
}

const transcript: unknown[] = [];
for (const step of steps) {
  if ("call" in step) transcript.push(await run(step.call, step.args));
  else if ("press" in step) transcript.push(await run("dispatch", [press(step.press)]));
  else if ("wait" in step) transcript.push({ sent: await take(step.wait) });
  else {
    const reply = waiting.shift() as Reply;
    if ("ok" in step.reply) reply.resolve(step.reply.ok);
    else reply.reject(Object.assign(new Error(step.reply.error.message), { name: step.reply.error.name }));
    transcript.push({ sent: [] });
  }
}
console.log(JSON.stringify(transcript));
