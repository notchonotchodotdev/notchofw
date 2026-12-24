# Agent instructions — Notcho

Read [spec.md](spec.md) §3 (engineering principles) before changing code. The design lives in `spec.md`. The working rules are in [todo.md](todo.md).

## Where the tasks live

- All tasks are in **OpenBoard**, project `notchofw`, key `NOT`. That is the only task list. Never add or track tasks in a markdown file or in TODO comments.
- CLI: `/Applications/OpenBoard.app/Contents/Helpers/openboard` (every command prints JSON).
- Ticket titles keep their planning ids, e.g. `NOT-1` = `T-001`. Each ticket blocks the next one, so work goes in order.

```bash
OB=/Applications/OpenBoard.app/Contents/Helpers/openboard
$OB next NOT                                    # next ticket
$OB show NOT-12                                 # scope, edge cases, history
$OB claim NOT-12 --agent claude                 # start: moves to In Progress, prints the claim key
$OB edit NOT-12 --append-notes "Gap review: …"  # record findings
$OB add NOT "T-xxx Title" --notes "…" --module "M…" --status todo   # new work found
$OB done NOT-12                                 # finish (only after the completion check)
$OB edit NOT-12 --commit-id <sha>               # attach the commit
$OB edit NOT-12 --append-notes "Commit: <sha>"  # fallback if --commit-id fails
```

New tasks go into the right module and get linked in order with `$OB link <before> blocks <new>` and `$OB link <new> blocks <after>`.

## How to work a ticket

1. `next` → `claim` → read the notes and the spec sections they cite.
2. **Red:** write the tests for every listed edge case and the happy path first. Run them and watch them fail.
3. **Green:** write the least code that makes them pass.
4. **Refactor** with the tests green. Keep SOLID: dependencies come through ports with fakes (spec §3.2), and native code stays humble (spec §3.3).

## Completion check — mandatory after every ticket, before the next one

Do every step. Don't mark a ticket Done or start the next one until all pass.

1. **All tests written.** Every edge case in the ticket's notes has a test, plus any found while working. Add the new ones to the notes.
2. **All tests pass:** `bun run test`.
3. **100 % coverage:** `bun run coverage` shows 100 % line and branch coverage. Exclusions are only allowed through `coverage-allowlist.md`, with a reason.
4. **Checks pass:** `bun run check`, plus `bun run mutation` for logic code (score ≥ 90 %; slow, also runs nightly in CI).
5. **Re-analyse for gaps.** Re-read the ticket, the spec sections it touches and the full diff. Look for:
   - Untested behaviour.
   - Missing edge cases.
   - SOLID violations.
   - Drift from the spec.
   - Anything later tickets now need.

   Fix in-scope gaps now. File out-of-scope gaps as new OpenBoard tasks. Append a "Gap review:" note to the ticket.
6. Commit with a conventional commit message. Mark the ticket `done` and attach the commit id. Only then move to the next ticket.

## Pull requests

- Branch from `main`, open the pull request into `main`, merge by fast-forward once `ci-ok` is green. Never push to `main` otherwise; CI doesn't run on `main` pushes (nightly covers it).
- `ci-ok` is the one required check. It doesn't wait for macOS: check `gates (xcode-27)` (and `native-binaries-macos` when it ran) and the local Mac check before merging. See [ADR 0017](docs/adr/0017-faster-pull-request-ci-on-main.md).
- Commit messages carry no `Co-Authored-By:`, `Claude-Session:` or "Generated with" line; the hook and CI reject them.

## Repository conventions

- Bun for TS packages and scripts; Vitest (on Node) for TS tests and coverage; Cargo for Rust; SwiftPM for `NotchoHostKit`.
- Scripts must work from any working directory, on macOS, Windows and Linux, and with paths that contain spaces.
- Everything is formatted and linted; nothing is excluded. Biome (TS, JSON, Markdown, YAML; rules of hooks on), taplo (TOML), shellcheck + shfmt (shell and git hooks), actionlint (workflows), canonical JSON for `.swift-format`, `rustfmt` + `clippy -D warnings`, `swift-format --strict`. `bun run check` enforces them; `bun run format` fixes formatting. The git hooks (`.githooks/`, installed by `bun install`) check staged files (pre-commit) and Conventional Commit messages (commit-msg); don't bypass them with `--no-verify`. [CONTRIBUTING.md](CONTRIBUTING.md) has the commit format and the allowlist process.
- Update `spec.md` (and an ADR in `docs/adr/` for significant decisions) in the same commit as any design change.
