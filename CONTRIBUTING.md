# Contributing to Notcho

The design lives in [spec.md](spec.md); §3 holds the engineering rules this page summarises. Tasks live in OpenBoard (project `notchofw`, key `NOT`), never in markdown files or TODO comments. See [AGENTS.md](AGENTS.md) for the `openboard` commands.

## Setup

Install the tools listed under _Requirements_ in the [README](README.md), then run `bun install`. It installs the dependencies and the git hooks in `.githooks/`:

- **pre-commit** lints and format-checks the staged files.
- **commit-msg** checks the message against Conventional Commits (see below).

Don't bypass them with `--no-verify`.

## The TDD loop

Every change is built test-first:

1. **Red.** Write tests for every edge case on the ticket, plus the happy path. Run them and watch them fail for the right reason.
2. **Green.** Write the least code that makes them pass.
3. **Refactor** with the tests green.

Edge cases you find along the way get a test too, and go into the ticket's notes.

## Definition of Done

A ticket is Done only when every step of the completion check passes (spec §3.5):

1. Every edge case has a test.
2. `bun run test` passes.
3. `bun run coverage` shows 100 % line and branch coverage.
4. `bun run check` passes, and `bun run mutation` scores at least 90 % on logic code.
5. A gap review (untested behaviour, missing edge cases, SOLID problems, spec drift) is appended to the ticket as a "Gap review:" note. In-scope gaps are fixed; the rest become new tickets.
6. The work is committed with a conventional message, the ticket is marked `done`, and the commit id is attached.

## Pull requests and CI

Branch from `main` and open a pull request into `main`; it merges by fast-forward once green, so CI doesn't run again on `main` (nightly covers it). CI runs the same gates on Linux, Windows and macOS, and compares benchmarks against the base branch. A benchmark more than 10 % slower fails. Jobs a change can't affect are skipped: a change limited to `docs/` and top-level Markdown runs only the check on Linux, and the native binaries build only when `crates/`, `packaging/`, the Cargo files, `rust-toolchain.toml` or a workflow change.

The one required check is **`ci-ok`**: it passes when every Linux and Windows job passed or was skipped. The macOS jobs (`gates (xcode-27)` and `native-binaries-macos`) report on their own, so a macOS runner that never arrives doesn't block it; read them, and run the Mac checks locally, before merging. See [ADR 0017](docs/adr/0017-faster-pull-request-ci-on-main.md).

**sccache** (optional): if you have [sccache](https://github.com/mozilla/sccache) installed, `export RUSTC_WRAPPER=sccache` shares compiled crates between worktrees, each of which otherwise builds its own `target/`. Nothing requires it.

## SOLID and ports

- **Dependencies come in through ports** (spec §3.2): the file system, processes, clocks, the network and the host are interfaces. Production code gets the real implementation from a composition root; tests get an in-memory fake. Each fake passes the same contract tests as the real port.
- **One responsibility per module.** When a module starts doing a second job, split it.
- **Open for extension.** New behaviour is a new implementation of an interface (a test suite, a linter, a mutation target), not another `if` in existing code.
- **Native code stays humble** (spec §3.3): Swift and other platform code only translates between the OS and the core. Logic lives in Rust or TypeScript where it can be tested.

## Coverage allowlist

Exclusions from the 100 % gate go only through [coverage-allowlist.md](coverage-allowlist.md). Use them for code that cannot run under the coverage tools, such as a process entry point. To add one:

1. Add a row to the table: the path (or glob) in backticks, relative to the repository root, and a one-line reason.
2. Make sure the code is still exercised somewhere, for example by `bun run verify-gates`, and say where in the reason.
3. Point it out in review. Each entry needs a reviewer's agreement.

`bun run check` rejects rows without a reason, absolute paths, paths outside the repository, duplicates and entries that match no file. `bun run coverage` warns when an entry is no longer needed.

## Commit messages

Commits follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/); the changelog is generated from them.

```text
type(scope)!: subject

Optional body: why the change was made.
```

- **type:** `build`, `chore`, `ci`, `docs`, `feat`, `fix`, `perf`, `refactor`, `revert`, `style` or `test`.
- **scope** (optional): the area changed, in lowercase, e.g. `core`, `sdk`, `gates`.
- **`!`** marks a breaking change.
- **subject:** what changed, in the imperative ("add", not "added"). It must not be empty.
- The first line is at most 72 characters. A body is separated by a blank line.
- Put the ticket's planning id in the subject or body, e.g. `(T-005)`.

- No attribution lines: a `Co-Authored-By:` or `Claude-Session:` trailer, or a "Generated with …" footer, is rejected (by the hook and by CI's `commits` job). Every commit is the maintainer's own.

Messages git writes itself (merges, reverts, `fixup!` and `squash!`) are accepted as they are, attribution lines aside.

## Licences and dependencies

Notcho is dual-licensed under MIT or Apache-2.0, and contributions are accepted under the same terms (see the [README](README.md#license)).

A new runtime dependency (a normal Cargo dependency or an npm `dependencies` entry) ships with Notcho, so it needs a licence that isn't copyleft. After adding one, run `bun run format` to regenerate `THIRD_PARTY_NOTICES` and commit it with the change. `bun run check` fails if you forget, if the dependency declares no licence, or if its only licence is GPL, LGPL or AGPL. A copyleft dependency is allowed only with a reason under `copyleftAllowed` in `gates.config.json`, and needs a reviewer's agreement. Dev dependencies aren't shipped and aren't checked.

## Design changes

A design change updates `spec.md` in the same commit as the code. A significant decision also gets an ADR in [docs/adr/](docs/adr/): copy [the template](docs/adr/template.md) to the next free number and fill it in. Spikes (spec §24) always end in an ADR.
