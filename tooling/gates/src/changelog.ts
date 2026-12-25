import type { Context } from "./suites.ts";

/** The sections of the release notes (spec §22), in order, and the commit types each takes. */
const SECTIONS: readonly (readonly [string, (type: string, breaking: boolean) => boolean])[] = [
  ["Breaking changes", (_, breaking) => breaking],
  ["Features", (type, breaking) => !breaking && type === "feat"],
  ["Fixes", (type, breaking) => !breaking && type === "fix"],
  ["Performance", (type, breaking) => !breaking && type === "perf"],
];
const HEADER = /^(?<type>[a-z]+)(?:\((?<scope>[a-z0-9][a-z0-9-]*)\))?(?<bang>!)?: (?<subject>.+)$/;
const BREAKING_FOOTER = /^BREAKING[ -]CHANGE: /m;

/** Release notes for `version` from the commit messages since the last release, oldest first, by Conventional Commits type. */
export function changelog(version: string, messages: readonly string[]): string {
  const commits = messages.flatMap((message) => {
    const groups = HEADER.exec(message.split("\n")[0] as string)?.groups;
    if (groups === undefined) return [];
    const { type, scope, bang, subject } = groups as { type: string; scope?: string; bang?: string; subject: string };
    return [{ type, breaking: bang !== undefined || BREAKING_FOOTER.test(message), line: `- ${scope ? `**${scope}:** ` : ""}${subject}` }];
  });
  const sections = SECTIONS.flatMap(([title, takes]) => {
    const lines = commits.filter(({ type, breaking }) => takes(type, breaking)).map(({ line }) => line);
    return lines.length === 0 ? [] : [`### ${title}\n\n${lines.join("\n")}\n`];
  });
  return [`## notcho ${version}\n`, ...(sections.length === 0 ? ["No user-facing changes.\n"] : sections)].join("\n");
}

/** `changelog <version>`: prints the release notes for the commits since the previous `v*` tag. */
export function runChangelog(ctx: Context, version: string): number {
  const { root, ports } = ctx;
  const git = (...args: string[]) => ports.exec("git", args, { cwd: root, capture: true });
  const previous = git("describe", "--tags", "--abbrev=0", "--match", "v*", "HEAD^");
  const log = git("log", "--format=%B%x00", previous.code === 0 ? `${previous.stdout.trim()}..HEAD` : "HEAD");
  if (log.code !== 0) {
    ports.log(`✗ git log failed (exit ${log.code})`);
    return 1;
  }
  const messages = log.stdout.split("\0").map((message) => message.trim());
  ports.log(changelog(version, messages.reverse()));
  return 0;
}
