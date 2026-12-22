# Notcho 1.0.0 — Work Tracking

Tasks live in **OpenBoard**, project **notchofw** (key `NOT`), not in this file.

- Tickets (`NOT-1` onward; more are added as work is found) are in build order. Each title keeps its T-/S- id from [spec.md](spec.md) planning, e.g. `NOT-1` = `T-001`.
- Modules = milestones `M0`…`M20`. Labels: `Spike`, `Needs you` (🙋: an account, a decision, or a check on real hardware).
- Each ticket's notes hold its scope, the edge cases that need tests, and any extra "done when" check.
- Each ticket blocks the next, so the board enforces the order.

Useful commands (`openboard` is at `/Applications/OpenBoard.app/Contents/Helpers/openboard`):

```bash
openboard next NOT                      # the next ticket to work on
openboard show NOT-1                    # scope, edge cases, history
openboard claim NOT-1 --agent claude    # start it (moves to In Progress)
openboard done NOT-1                    # finish it (after the Definition of Done holds)
```

## Rules

1. **One ticket at a time, in order.** Each ticket is blocked by the one before it. A ticket moves to _In Progress_ only when every ticket above it is _Done_. Work-in-progress limit: 1.
2. **TDD.** For every ticket:
   1. Write the listed edge-case tests and the happy-path tests first. Commit them failing (red).
   2. Write the least code that makes them pass (green).
   3. Refactor with the tests green.
3. **Definition of Done for every ticket.** All of these must hold:
   - Every edge case listed on the ticket has a test, plus any found while working (add them to the ticket).
   - Line and branch coverage of the ticket's code is 100 %. Exclusions are only via the allowlist (§3.1), with a reason.
   - Logic crates: the mutation score of the changed code is ≥ 90 % (`cargo-mutants` / Stryker, run locally for the ticket).
   - SOLID check: new dependencies come in through a port; no module gained a second responsibility; each new port has a fake that passes the same contract tests.
   - Lint, format and type checks pass. CI is green on every OS the ticket touches.
   - Docs and TSDoc are updated if a public API changed.
   - The ticket is moved to _Done_ in OpenBoard with its commit id (`openboard done NOT-n`, `--commit-id`; if `--commit-id` fails, `--append-notes "Commit: <sha>"`).
4. **Spikes** (S-tickets) are time-boxed, throwaway, and exempt from coverage. They end in an ADR in `docs/adr/` and may add or change tickets.
5. 🙋 marks a ticket that needs you: an account, a credential, a decision, or a check on real hardware.
6. Ticket IDs never change. New tickets get the next free T-number in their milestone and are added in OpenBoard at the right position, blocked by the ticket before them.

Ticket format: **title** · _Edge cases_ that must have tests · _Done when_ (extra checks beyond the Definition of Done).

## After 1.0.0 (not tracked for this release)

- Windows host: floating island, Win32 + Direct2D/WinUI renderer (1.1)
- Linux host: GTK 4 renderer, Wayland layer-shell + X11 (1.2)
- Auto-update for Notcho.app (Sparkle) (1.1)
- Plugin signing (removes the update-impersonation risk) and a plugin directory
- Media / now-playing permission
- `Canvas` component; `Intl` in the sandbox
- Homebrew cask
