import { createHash } from "node:crypto";
import { basename, isAbsolute, join } from "node:path";
import semver from "semver";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { type Answer, call, nativeError, refusal, storedToken, waits } from "./market.ts";
import { nativeNotcho } from "./native.ts";
import type { Ports } from "./ports.ts";
import { MANIFEST, parseObject } from "./project.ts";

// `notcho publish` (spec §18, ADR 0032 §7): uploads the packed package, and app builds, to the marketplace for review.

const LISTING = "--listing";
const WAIT = "--wait";
const FEED = "--feed";
const OSES = ["macos", "windows", "linux"];
/** How often `--wait` asks whether review is over. */
const POLL_MS = 30_000;
const MB = 1024 * 1024;
const PENDING = "pending";
/** What a version is in while review isn't over: `--wait` keeps asking. */
const IN_REVIEW = new Set([PENDING, "in_review", "approved"]);
/** `--wait`'s exit code when Ctrl-C stops it before review is over. */
const STILL_IN_REVIEW = 3;
/** What to do about a refusal, after the marketplace's own message. */
const HINTS: Readonly<Record<string, string>> = {
  unauthorized: ": run notcho login",
  not_found: ": create the listing with notcho publish --listing",
};

/** The marketplace's `{ error: { code, message } }` as `message (code)` and a hint, else as `refusal` reads it. */
function explain(answer: Answer): string {
  const { code, message } = (answer.json.error ?? {}) as { code?: unknown; message?: unknown };
  if (typeof code !== "string" || typeof message !== "string") return refusal(answer);
  return `${message} (${code})${HINTS[code] ?? ""}`;
}

/** The `state` of an answer with one, and the version it describes, else why there is none. */
function stateOf(answer: Answer | { error: string }): { state: string; json: Record<string, unknown> } | { error: string } {
  if ("error" in answer) return answer;
  const { state } = answer.json;
  return typeof state === "string" && answer.status < 300 ? { state, json: answer.json } : { error: explain(answer) };
}

/** A published package URL's last segment: a plain file name, never `..` or a path. */
const FILE_NAME = /\/([\w-][\w.-]*)$/;

/**
 * ADR 0032 §4 step 5: the countersigned package has new bytes, so the developer's feed must name
 * them. Downloads `version`'s package, checks it is the one the marketplace published, has the
 * native notcho (which checks it is signed by the developer's key) sign a feed listing it where it
 * is served, and uploads that feed. Undefined when done, else why not.
 */
async function resignFeed(
  ports: Ports,
  { native, project, path, label, token, saveAs }: Record<"native" | "project" | "path" | "label" | "token" | "saveAs", string>,
  version: Record<string, unknown>,
): Promise<string | undefined> {
  const { url, sha256 } = version;
  const name = typeof url === "string" ? FILE_NAME.exec(url)?.[1] : undefined;
  if (name === undefined) return `the marketplace gave no package URL for ${label}`;
  const got = await ports.download(url as string);
  if (got === undefined) return `couldn't download ${url}`;
  if (got.status !== 200) return `${url} answered HTTP ${got.status}`;
  if (`sha256:${createHash("sha256").update(got.bytes).digest("hex")}` !== sha256) {
    return `${url} isn't the package the marketplace published: its SHA-256 differs`;
  }
  const dir = ports.makeTempDir("notcho-publish-");
  try {
    const [file, feed] = [join(dir, name), join(dir, "feed.json")];
    ports.writeBytes(file, got.bytes);
    const signed = await ports.run(native, ["feed", feed, (url as string).slice(0, -name.length), file], project);
    if (signed.code !== 0) return nativeError(signed.stderr) || `the update feed of ${label} couldn't be signed`;
    // ADR 0032 §4: an app build must bundle the countersigned package, so it replaces the one uploaded.
    ports.writeBytes(join(project, saveAs), got.bytes);
    ports.out(`saved the countersigned package as ${saveAs}: build your app with it`);
    const put = await call(ports, "PUT", `${path}/feed`, { bytes: ports.readBytes(feed) as Uint8Array, type: "application/json" }, token);
    if ("error" in put) return put.error;
    return put.status === 204 ? undefined : explain(put);
  } finally {
    ports.remove(dir);
  }
}

/** The listing's metadata (ADR 0032 §7): notcho.json's name and description, under package.json's `marketplace`. */
function listingInput(project: string, ports: Ports, manifest: Record<string, unknown>): Record<string, unknown> | { error: string } {
  const section = parseObject(ports.readText(join(project, "package.json")))?.marketplace ?? {};
  if (typeof section !== "object" || Array.isArray(section)) return { error: "package.json's marketplace must be an object" };
  const input = { kind: "plugin", name: manifest.name, summary: manifest.description, ...section } as Record<string, unknown>;
  if (typeof input.summary !== "string") {
    return { error: "the listing needs a summary: a description in notcho.json, or marketplace.summary in package.json" };
  }
  return input;
}

export function publishCommand(ports: Ports): Command {
  return {
    name: "publish",
    summary: "upload <id>-<version>.notchoplugin, and app builds, to the marketplace for review",
    flags: {
      [LISTING]: "first create the listing, or replace its metadata, from notcho.json and package.json's marketplace section",
      [WAIT]:
        "wait until review of the version and its builds is over and show their final states; once the version is published, re-sign your update feed for the countersigned package and upload it",
      [FEED]:
        "upload nothing: re-sign the update feed for this version's countersigned package, or for the published version given after it (e.g. --feed 1.2.0, to drop a pulled version), and upload it (a feed expires after 30 days)",
    },
    operands: { usage: "[<os>=<file>...]", summary: "app builds of this version to upload too, os being macos, windows or linux" },
    async run({ project, flags, operands }) {
      const fail = (reason: string) => {
        ports.err(`notcho publish: ${reason}`);
        return EXIT.failure;
      };
      const feedDone = (failed: string | undefined) => {
        if (failed !== undefined) return fail(failed);
        ports.out(`uploaded the update feed of ${label}, re-signed for the countersigned package`);
        return EXIT.ok;
      };
      const usage = (reason: string) => {
        ports.err(`notcho publish: ${reason}`);
        ports.err("Run notcho publish --help for its usage.");
        return EXIT.usage;
      };
      const feedOnly = flags.has(FEED);
      // `--feed <version>`: an exact version, so it is one path segment of the marketplace's URL.
      const [feedVersion, ...more] = feedOnly ? operands : [];
      const notVersion = feedVersion !== undefined && semver.valid(feedVersion) !== feedVersion;
      if (feedOnly && (notVersion || more.length > 0 || flags.has(LISTING) || flags.has(WAIT))) {
        return usage(
          "--feed only re-signs the feed, of this version or the one given after it (e.g. 1.2.0): it takes no builds, --listing or --wait",
        );
      }
      const builds: { os: string; path: string }[] = [];
      for (const operand of feedOnly ? [] : operands) {
        // Without `=`, `os` loses its last letter and isn't one.
        const at = operand.indexOf("=");
        const [os, file] = [operand.slice(0, at), operand.slice(at + 1)];
        if (!OSES.includes(os) || file === "") return usage(`expected <os>=<file> with os macos, windows or linux, not "${operand}"`);
        builds.push({ os, path: isAbsolute(file) ? file : join(ports.cwd, file) });
      }
      const native = nativeNotcho(ports);
      if ("error" in native) return fail(native.error);
      const manifest = parseObject(ports.readText(join(project, MANIFEST))) ?? {};
      const { id } = manifest;
      const version = feedVersion ?? manifest.version;
      if (typeof id !== "string" || typeof version !== "string") return fail(`${MANIFEST} needs an id and a version: run notcho validate`);
      const path = `/v1/listings/${id}`;
      const label = `${id} ${version}`;
      const saveAs = `${id}-${version}.notchoplugin`;
      const signIn = async () =>
        (await storedToken(ports, native.path)) ?? { error: "not signed in to the marketplace: run notcho login first" };
      if (feedOnly) {
        const stored = await signIn();
        if ("error" in stored) return fail(stored.error);
        const found = stateOf(await call(ports, "GET", `${path}/versions/${version}`, undefined, stored.token));
        if ("error" in found) return fail(found.error);
        if (found.state === "pulled") {
          return fail(
            `${label} was pulled: hosts get no update feed while yours lists it; sign one for a published version with notcho publish --feed <version>`,
          );
        }
        if (found.state !== "published") {
          return fail(`${label} is ${found.state}, not published: there is no countersigned package to list`);
        }
        return feedDone(await resignFeed(ports, { native: native.path, project, path, label, token: stored.token, saveAs }, found.json));
      }
      const packagePath = join(project, saveAs);
      const packageBytes = ports.readBytes(packagePath);
      if (packageBytes === undefined) return fail(`${packagePath} doesn't exist: run notcho pack --sign first`);
      const missing = builds.find((build) => !ports.exists(build.path));
      if (missing !== undefined) return fail(`${missing.path} doesn't exist`);
      const listing = flags.has(LISTING) ? listingInput(project, ports, manifest) : undefined;
      if (listing !== undefined && "error" in listing) return fail(listing.error as string);

      const stored = await signIn();
      if ("error" in stored) return fail(stored.error);
      const { token } = stored;

      if (listing !== undefined) {
        const saved = await call(ports, "PUT", path, { json: listing }, token);
        if ("error" in saved) return fail(saved.error);
        if (saved.status !== 200) return fail(explain(saved));
        ports.out(`saved the listing ${id}`);
      }
      // Builds of a version uploaded already (the app is built after the version is published, ADR 0032 §4) go up alone.
      const asked = builds.length > 0 ? await call(ports, "GET", `${path}/versions/${version}`, undefined, token) : undefined;
      // Not found: the version isn't uploaded yet.
      const already = asked !== undefined && ("error" in asked || asked.status !== 404);
      const uploaded = stateOf(
        already ? asked : await call(ports, "POST", `${path}/versions`, { bytes: packageBytes, type: "application/zip" }, token),
      );
      if ("error" in uploaded) return fail(uploaded.error);
      ports.out(
        already ? `${label} is uploaded already (${uploaded.state}): uploading its builds only` : `uploaded ${label}: ${uploaded.state}`,
      );
      // The state of each build uploaded, by system: `--wait` waits for them too.
      const waiting = new Map<string, { file: string; state: string }>();
      for (const build of builds) {
        const file = basename(build.path);
        const bytes = ports.readBytes(build.path) as Uint8Array;
        const url = `${path}/versions/${version}/builds/${build.os}?file=${encodeURIComponent(file)}`;
        ports.out(`uploading the ${build.os} build ${file} (${(bytes.length / MB).toFixed(1)} MB)…`);
        const built = stateOf(await call(ports, "PUT", url, { bytes, type: "application/octet-stream" }, token));
        if ("error" in built) return fail(built.error);
        ports.out(`uploaded the ${build.os} build ${file}: ${built.state}`);
        waiting.set(build.os, { file, state: built.state });
      }
      if (!flags.has(WAIT)) return EXIT.ok;

      let { state, json } = uploaded;
      const inReview = () => IN_REVIEW.has(state) || [...waiting.values()].some((build) => IN_REVIEW.has(build.state));
      if (inReview()) ports.out("Waiting for review (Ctrl-C to stop)…");
      const wait = waits(ports);
      while (inReview()) {
        if (!(await wait(POLL_MS))) {
          ports.err(`notcho publish: stopped waiting; ${label} or its builds are still in review`);
          return STILL_IN_REVIEW;
        }
        const polled = stateOf(await call(ports, "GET", `${path}/versions/${version}`, undefined, token));
        if ("error" in polled) return fail(polled.error);
        if (polled.state !== state) ports.out(`${label}: ${polled.state}`);
        ({ state, json } = polled);
        for (const { os, state: now } of (json.builds ?? []) as { os: string; state: string }[]) {
          const build = waiting.get(os);
          if (build === undefined || build.state === now) continue;
          ports.out(`the ${os} build ${build.file}: ${now}`);
          build.state = now;
        }
      }
      if (state !== "published") return EXIT.failure;
      const fed = feedDone(await resignFeed(ports, { native: native.path, project, path, label, token, saveAs }, json));
      const [os, build] = [...waiting].find(([, build]) => build.state !== "published") ?? [];
      return fed === EXIT.ok && build !== undefined ? fail(`the ${os} build ${build.file} is ${build.state}`) : fed;
    },
  };
}
