# 0023. Agent-friendly plugin projects

- **Status:** Accepted
- **Date:** 2026-12-25
- **Ticket:** NOT-372 (T-1220)

## Context

More and more plugins will be written with a coding agent: Claude Code, OpenAI Codex or OpenCode. An agent starting in a fresh project doesn't know that a plugin runs in a sandbox with no DOM, that each API needs a permission, or which commands check its work, so it guesses, and the guesses fail late (a type error at build time, a permission error at run time). It can only check what a command tells it, and it reads text best from a file it finds by itself.

The ticket listed ideas: agent instructions in the scaffold, `llms.txt`, an MCP server, `--json` output everywhere, agent plugins or skills, TSDoc, a headless simulator and an eval.

## Decision

We will ship the smallest set that lets an agent learn the rules and check its own work, all of it plain files and flags the tools already have:

- **`AGENTS.md` and `CLAUDE.md` in every new project.** `create-notcho-app` writes `AGENTS.md`, which Codex, OpenCode and most other agents read, and `CLAUDE.md`, which is only `@AGENTS.md`: Claude Code reads it as an import, so one text serves all three. It covers the plugin model, the sandbox's globals, the permissions and which APIs need them, the limits, the scripts that check the work in order (`test`, `build`, `lint`, `pack`), `@notcho/test`'s API with an example, and where the docs are. A test keeps every `bun run <script>` it names a script the project has.
- **`llms.txt` and `llms-full.txt` on the site.** The site build writes them from `docs/` (the guides in the sidebar's order), so they can't drift and need no gate of their own.
- **`--json` on `notcho build` and `notcho doctor`**, as `notcho validate` has. `build --json` prints only validate's report shape, a tool's failure included as a finding without a `file`; `doctor --json` prints `{ ok, checks: [{ level, message }] }`.

## Alternatives considered

- **`notcho test --json`.** `bun test` owns that output and has no JSON reporter; parsing its text or JUnit would be a second test reporter to keep. Its exit code and `file:line` failures already serve an agent. Left out.
- **An MCP server (`notcho mcp`)** exposing validate, build, test, pack and the simulator. Every agent named already runs shell commands, so the same commands with `--json` give it the same answers with nothing new to install or keep in step. Revisit when an eval shows agents failing for want of it.
- **A headless simulator (render to PNG or JSON).** `@notcho/test` already renders in the real core and exposes the trees; a picture adds little an agent can check.
- **Claude Code plugins, skills or slash commands, and Codex or OpenCode equivalents.** Three formats to maintain for what `AGENTS.md` already says. Revisit if agents keep missing a workflow it describes.
- **Stable error codes with fix hints.** The messages already say what to do; codes are worth it once a tool consumes them.
- **An agent eval** (a fresh scaffold, three tasks, success and turns before and after). Worth running before the next step, not a shipping part of the framework.
- **A committed `llms.txt` kept in sync by a gate.** Generating it at build is simpler and can't go stale.

## Consequences

- An agent in a new project reads the rules before it writes code and has a command for each check, with JSON where it wants it.
- `AGENTS.md` must change when the scripts, the permissions or `@notcho/test`'s API do; its test catches a renamed script, not a stale sentence.
- `llms.txt` points at `notchonotcho.dev`, like the manifests' `$schema`, so it resolves once the domain (NOT-384) is set.
- Spec §12.2 (the site's files) and §18 (`build`, `doctor`, `create-notcho-app`) change. TSDoc on every SDK export stays with NOT-174.
