import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { nativeNotcho } from "./native.ts";
import type { Ports } from "./ports.ts";
import { parseObject } from "./project.ts";

/** The marketplace (ADR 0032), unless `NOTCHO_MARKET_URL` names another (a local or staging one). */
export const MARKET_URL = "https://market.notchonotcho.dev";
export const MARKET_VAR = "NOTCHO_MARKET_URL";
/** The device authorization grant's client and grant type (RFC 8628 §3.4). */
const CLIENT_ID = "notcho-cli";
const DEVICE_GRANT = "urn:ietf:params:oauth:grant-type:device_code";
/** RFC 8628 §3.5: each `slow_down` adds 5 seconds to the interval. */
const SLOW_DOWN_SECONDS = 5;
/** RFC 8628 §3.2's defaults: an interval of 5 seconds, and the marketplace's 10-minute grant when `expires_in` is missing. */
const POLL_SECONDS = 5;
const EXPIRES_SECONDS = 600;
const EXPIRED = "the code expired before it was approved: run notcho login again";

/** The marketplace's origin, without a trailing `/`. */
export function marketUrl(ports: Ports): string {
  return (ports.env[MARKET_VAR] || MARKET_URL).replace(/\/+$/, "");
}

/** How to open `url` in the default browser on `platform`, without a shell. */
export function opener(platform: NodeJS.Platform, url: string): [string, string[]] {
  if (platform === "darwin") return ["open", [url]];
  if (platform === "win32") return ["rundll32", ["url.dll,FileProtocolHandler", url]];
  return ["xdg-open", [url]];
}

/** The OS as the app's network client names it in its User-Agent (ADR 0032 §7): macos, windows or linux. */
const OS_NAMES: Partial<Record<NodeJS.Platform, string>> = { darwin: "macos", win32: "windows" };
export const osName = (platform: NodeJS.Platform): string => OS_NAMES[platform] ?? platform;

export type Answer = { status: number; json: Record<string, unknown> };
/** A request's body: a form, JSON, or bytes of a content type. */
type Body = { form: Record<string, string> } | { json: unknown } | { bytes: Uint8Array; type: string };

/** Sends `method` to the API path `path` with `body` and the token if given; the answer, its body parsed ({} when not JSON). */
export async function call(ports: Ports, method: string, path: string, body?: Body, token?: string): Promise<Answer | { error: string }> {
  const url = `${marketUrl(ports)}${path}`;
  const headers: Record<string, string> = {
    "user-agent": `notcho/${ports.version} (${osName(ports.platform)})`,
    accept: "application/json",
  };
  if (token !== undefined) headers.authorization = `Bearer ${token}`;
  let sent: string | Uint8Array | undefined;
  if (body !== undefined && "form" in body) {
    headers["content-type"] = "application/x-www-form-urlencoded";
    sent = new URLSearchParams(body.form).toString();
  } else if (body !== undefined && "json" in body) {
    headers["content-type"] = "application/json";
    sent = JSON.stringify(body.json);
  } else if (body !== undefined) {
    headers["content-type"] = body.type;
    sent = body.bytes;
  }
  const answer = await ports.request(url, { method, headers, body: sent });
  if (answer === undefined) return { error: `couldn't reach ${marketUrl(ports)}` };
  return { status: answer.status, json: parseObject(answer.body) ?? {} };
}

const post = (ports: Ports, path: string, body?: Body, token?: string) => call(ports, "POST", path, body, token);

/** Why the API refused: its `{ error: { message } }`, OAuth's `{ error }`, else the status. */
export function refusal(answer: Answer): string {
  const error = answer.json.error;
  if (typeof error === "string") return error;
  const message = (error as { message?: unknown } | undefined)?.message;
  return typeof message === "string" ? message : `HTTP ${answer.status}`;
}

const strings = (json: Record<string, unknown>, ...keys: string[]): string[] | undefined => {
  const values = keys.map((key) => json[key]);
  return values.every((value) => typeof value === "string") ? (values as string[]) : undefined;
};

/** What the native notcho said went wrong, without its `notcho: `. */
export const nativeError = (stderr: string) => stderr.trim().replace("notcho: ", "");

/** The stored marketplace token, undefined when there is none, or why it couldn't be read: the native notcho keeps it in the OS keychain. */
export async function storedToken(ports: Ports, native: string): Promise<{ token: string } | { error: string } | undefined> {
  const shown = await ports.run(native, ["market-token", "show"], ports.cwd);
  if (shown.code === 0) return { token: shown.stdout.trim() };
  if (shown.code === 3) return undefined;
  return { error: nativeError(shown.stderr) || "the marketplace token couldn't be read" };
}

/** Waits that Ctrl-C cuts short: each resolves true when its time came, false once the user interrupted. */
export function waits(ports: Ports): (ms: number) => Promise<boolean> {
  let stopped = false;
  let wake = () => {};
  void ports.interrupted().then(() => {
    stopped = true;
    wake();
  });
  return (ms) =>
    new Promise<void>((resolve) => {
      const cancel = ports.after(ms, resolve);
      wake = () => {
        cancel();
        resolve();
      };
    }).then(() => !stopped);
}

/** A command that needs the native notcho, which keeps the token and the key. */
function nativeCommand(
  ports: Ports,
  command: Omit<Command, "run" | "flags" | "anywhere">,
  run: (native: string, operands: readonly string[]) => Promise<number>,
): Command {
  return {
    ...command,
    anywhere: true,
    flags: {},
    async run({ operands }) {
      const native = nativeNotcho(ports);
      if ("error" in native) {
        ports.err(`notcho ${command.name}: ${native.error}`);
        return EXIT.failure;
      }
      return run(native.path, operands);
    },
  };
}

/** `notcho login`: the device authorization grant (RFC 8628). Shows a code, opens the browser, polls until it is approved, and keeps the scoped token in the OS keychain beside the signing key. */
export function loginCommand(ports: Ports): Command {
  const fail = (reason: string) => {
    ports.err(`notcho login: ${reason}`);
    return EXIT.failure;
  };
  return nativeCommand(
    ports,
    { name: "login", summary: "sign in to the marketplace and keep a publish token in the OS keychain" },
    async (native) => {
      const started = await post(ports, "/v1/auth/device", { form: { client_id: CLIENT_ID, scope: "publish:*" } });
      if ("error" in started) return fail(started.error);
      const fields = strings(started.json, "device_code", "user_code", "verification_uri", "verification_uri_complete");
      if (fields === undefined) return fail(`the marketplace didn't start signing in: ${refusal(started)}`);
      const [deviceCode, userCode, uri, complete] = fields as [string, string, string, string];
      // A server asking for polls under a second is read as the default, so a bad answer can't make the CLI hammer it.
      const given = Number(started.json.interval);
      let interval = given >= 1 ? given : POLL_SECONDS;
      const expires = Number(started.json.expires_in);
      const deadline = ports.now() + (expires > 0 ? expires : EXPIRES_SECONDS) * 1000;
      ports.out(`Open ${uri} and enter the code ${userCode}.`);
      if (/^https?:\/\//.test(complete)) {
        const [command, args] = opener(ports.platform, complete);
        await ports.run(command, args, ports.cwd);
      }
      ports.out("Waiting for you to approve it in the browser (Ctrl-C to stop)…");
      const wait = waits(ports);
      for (;;) {
        if (!(await wait(interval * 1000))) return fail("stopped before the code was approved");
        if (ports.now() > deadline) return fail(EXPIRED);
        const polled = await post(ports, "/v1/auth/token", {
          form: { grant_type: DEVICE_GRANT, device_code: deviceCode, client_id: CLIENT_ID },
        });
        if ("error" in polled) return fail(polled.error);
        const token = strings(polled.json, "access_token")?.[0];
        if (token !== undefined) {
          return (await ports.exec(native, ["market-token", "save"], ports.cwd, { NOTCHO_MARKET_TOKEN: token })) === EXIT.ok
            ? EXIT.ok
            : EXIT.failure;
        }
        const error = refusal(polled);
        if (error === "authorization_pending") continue;
        if (error === "slow_down") {
          interval += SLOW_DOWN_SECONDS;
          continue;
        }
        if (error === "access_denied") return fail("the code was denied in the browser");
        if (error === "expired_token") return fail(EXPIRED);
        return fail(`the marketplace refused the sign-in: ${error}`);
      }
    },
  );
}

/** `notcho logout`: ends the token at the marketplace and removes it from the OS keychain. */
export function logoutCommand(ports: Ports): Command {
  return nativeCommand(
    ports,
    { name: "logout", summary: "sign out of the marketplace and remove the token from the OS keychain" },
    async (native) => {
      const stored = await storedToken(ports, native);
      if (stored === undefined) {
        ports.out("not signed in");
        return EXIT.ok;
      }
      if ("error" in stored) {
        ports.err(`notcho logout: ${stored.error}`);
        return EXIT.failure;
      }
      const ended = await post(ports, "/v1/auth/signout", undefined, stored.token);
      // 401: the token had already ended (revoked on the website).
      const why = "error" in ended ? ended.error : [204, 401].includes(ended.status) ? undefined : refusal(ended);
      if (why !== undefined) ports.err(`notcho logout: the marketplace didn't end the token (${why}): revoke it on the website`);
      return (await ports.exec(native, ["market-token", "delete"], ports.cwd)) === EXIT.ok ? EXIT.ok : EXIT.failure;
    },
  );
}

/** `notcho keys link <code>`: links the signing key to the signed-in account, with a fresh one-time code (ADR 0032 §2). */
export async function linkKey(ports: Ports, native: string, code: string): Promise<number> {
  const fail = (reason: string) => {
    ports.err(`notcho keys link: ${reason}`);
    return EXIT.failure;
  };
  const stored = await storedToken(ports, native);
  if (stored === undefined) return fail("not signed in to the marketplace: run notcho login first");
  if ("error" in stored) return fail(stored.error);
  const challenge = await post(ports, "/v1/keys/challenge", undefined, stored.token);
  if ("error" in challenge) return fail(challenge.error);
  const fields = strings(challenge.json, "account", "nonce");
  if (fields === undefined) return fail(refusal(challenge));
  const [account, nonce] = fields as [string, string];
  const signed = await ports.run(native, ["keys", "sign-link", account, nonce], ports.cwd);
  if (signed.code !== 0) return fail(nativeError(signed.stderr));
  const { key, signature } = JSON.parse(signed.stdout) as { key: string; signature: string };
  const linked = await post(ports, "/v1/keys/link", { json: { nonce, key, signature, code } }, stored.token);
  if ("error" in linked) return fail(linked.error);
  if (linked.status !== 204) return fail(refusal(linked));
  ports.out(`linked ${key} to your marketplace account`);
  return EXIT.ok;
}
