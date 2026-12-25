# 0017. Faster pull request CI on main, with one required check

- **Status:** Accepted
- **Date:** 2026-12-24
- **Ticket:** NOT-340 (T-019)

## Context

Spike NOT-340 measured the last 30 CI runs:

- Hosted macOS runners are the bottleneck. macOS jobs often waited 15-20 minutes and then failed with "The job was not acquired by Runner of type hosted even after multiple attempts" (6 of the last 10 runs on `main`). The tests weren't flaky.
- Each merge asked for 6 macOS jobs: `gates (xcode-27)` and the darwin-arm64 and darwin-x64 binaries on the pull request, then the same three again on the push to `main` of the same SHA (merges fast-forward).
- Merging was serial: rebase, a local Mac check (5-10 minutes), CI (about 17 minutes plus the queue), merge. That is 30-40 minutes a pull request, 2.5-3 hours for a wave of 5.
- Branch protection required each job by name, so a docs-only change waited for Rust and Swift gates it can't affect, and a starved macOS runner blocked a merge outright.
- Nothing stopped a commit carrying a co-author trailer or a tool footer, which the single-author identity rule forbids.

## Decision

We will keep pull requests into `main` and make their CI faster and stricter (spike options 1, 2, 3, 5 and the trailer check):

- **No run on push to `main`.** `main` only fast-forwards to a pull request's head, whose SHA CI already tested; the nightly workflow (scheduled, so on `main`) covers it.
- **A `changes` job** diffs the pull request's merge commit against its base and sets two flags. `code` is false only when every changed file is under `docs/` or is top-level Markdown other than `coverage-allowlist.md`; then `gates` runs only the check (lint and format) on Linux, and Windows, macOS, `dependencies` and `bench` are skipped. `native` is true when `crates/`, `packaging/`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` or a workflow changes; only then do the native binaries build. Plain `git diff`, no third-party action.
- **One macOS job builds both darwin binaries** (`native-binaries-macos`; x64 is cross-compiled), still uploaded as `notcho-darwin-arm64` and `notcho-darwin-x64`.
- **One required check, `ci-ok`.** It runs last (`if: always()`) and needs `changes`, `gates` (Linux and Windows), `commits`, `dependencies`, `bench` and the Linux and Windows `native-binaries`. It passes when each passed or was skipped by path, and fails when one failed or was cancelled, or when `changes` didn't succeed. It doesn't need the macOS jobs: `gates (xcode-27)` and `native-binaries-macos` still run on every pull request that touches code and report as their own checks, and the local Mac check still runs before a merge, but a runner that never arrives can't block `ci-ok`. The gates steps live in a reusable workflow (`gates.yml`) so the macOS call can be a separate job from the Linux and Windows matrix.
- **`commits` rejects attribution.** `lintCommitMessage` (the commit-msg hook, and the `commits` job for every commit of a pull request) rejects a message with a `Co-Authored-By:` or `Claude-Session:` line, or a line starting "Generated with", case-insensitively.

Job graph of a pull request:

```text
changes ──> gates (ubuntu-latest), gates (windows-latest) [windows: code]  ──┐
        ──> dependencies [code], bench [code]                             ├──> ci-ok
        ──> native-binaries: win32-x64, linux-x64, linux-arm64 [native]   │
commits ──────────────────────────────────────────────────────────────────┘
changes ──> gates (xcode-27) [code], native-binaries-macos [native]   (own checks, not in ci-ok)
```

[code]: skipped for a docs-only change. [native]: only when native inputs change.

**Before:** a code pull request asked for 3 macOS jobs and its merge for 3 more; a run took about 17 minutes plus a 15-20 minute macOS queue, and failed when no Mac arrived. **After:** a pull request asks for at most 2 macOS jobs (none for docs-only, 1 unless native code changed), the merge for none, and `ci-ok` waits only for Linux and Windows runners.

## Alternatives considered

- **A `staging` branch** (option 4): pull requests into `staging` without macOS, the full matrix once per batch on pushes to `staging`, `main` fast-forwarded to a green `staging` tip. It catches integration breaks between pull requests that per-PR checks miss (3 in the 24 December stack). Deferred until after 1.0 (NOT-373), so the release work keeps one branch.
- **GitHub merge queue.** Rejected: it writes merge commits as GitHub, breaking the rule that every commit is the maintainer's.
- **A self-hosted macOS runner** on the development Mac (option 6). Rejected: the repository is public, and a fork's pull request must never run on it; isolating it (a separate user, same-repo pull requests only, approvals) costs more than it saves.
- **sccache in CI** (option 7). Rejected after measuring (NOT-374, PR #192, 2026-12-25): sccache 0.0.11's action on the Actions cache, with `rust-cache` keeping only the registry. Against `rust-cache` alone (10.6 min on Ubuntu, 20.8 on Windows), the gates took 13.2 and 23.2 min with an empty cache and 8.6 and 19.8 min on a rerun (Rust hit rate 61 % on Ubuntu). Pull request caches are private to their pull request, so each batch starts cold, and that is slower than today; the warm gain is 2 minutes on Ubuntu only. It also writes one cache entry per compiled object (about 300 in one run), crowding `rust-cache` out of the 10 GB repository cache. Locally it stays optional (CONTRIBUTING.md).
- **Required checks per job.** Rejected: a skipped job never reports, so a path-skipped required check blocks the merge forever.

## Consequences

- Branch protection on `main` requires `ci-ok` instead of the per-job checks; `enforce_admins` and signed commits can then be turned on without the macOS queue blocking every merge.
- A macOS-only failure doesn't block `ci-ok`; the merger reads `gates (xcode-27)` and the local Mac check before merging. Nightly runs `gates (xcode-27)` on `main` (NOT-378), so what slipped through fails there. The `changes` and `ci-ok` rules moved from inline shell into the gates CLI (`ci-changes`, `ci-ok` in `tooling/gates/src/ci.ts`) with unit tests; both jobs now install Bun and Node, a few seconds each.
- A docs-only pull request runs in a few minutes on one Linux runner.
- Check names change: `gates (…)` now read `gates (…) / gates`, as the steps run in a called workflow.
- Spec §17 (CI) changes.

## Amendment: a bench that resists runner noise (NOT-375)

`bench` blocked `ci-ok` three times on code that didn't change. Two causes: `session_press_to_frame` kept one session for the whole bench, and its plugin stopped running after about 180,000 presses, so later samples only dropped events at a third of the cost; and the session benches timed the wall clock across four threads, whose wake-ups on a shared runner moved the result by 25 % or more. The session benches now start a session per batch and time the process's CPU time, and `bench-compare` checks the median's change (lower bound of its 95 % confidence interval over 10 %), not the mean's, which a few stalled samples moved. Spec §20.
