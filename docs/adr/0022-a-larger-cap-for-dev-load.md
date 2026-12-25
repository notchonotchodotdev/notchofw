# 0022. A larger cap for `dev.load`

- **Status:** Accepted
- **Date:** 2026-12-25
- **Ticket:** NOT-332 (T-1604c)

## Context

Spec §14.2 capped every message at 4 MB. A side-load's `dev.load` carries the package's images (§13.4, §16), and a package may unpack to 50 MiB (§12.1); in base64 that is a third more. So a plugin that installs fine as a `.notchoplugin` couldn't be side-loaded: the developer connection's 8 MB frame limit closed the socket, the dev host's stdin answered `too-large`, and `notcho dev --app` refused to send it. The loads come from the developer's own CLI over loopback (the developer connection behind its token) or a pipe, never from a plugin.

## Decision

We will let a `dev.load` be up to 72 MiB (`MAX_DEV_LOAD_BYTES` in `notcho-protocol::wire`): 50 MiB in base64 is 66.7 MiB, and the rest is room for the JSON around it. Every other message keeps the 4 MB cap. `Envelope::parse` reads the `type` of a message only when it is over 4 MB, skipping its other values, so small messages cost nothing more. The developer connection's frame limit becomes 76 MiB, a `dev.load` at its cap and 4 MB more, so one just over the cap is still read and answered `too-large` with its id; the simulator tab's socket keeps 8 MB, as it takes no `dev.load`. `notcho dev --app` checks a load against 72 MiB before sending it.

## Alternatives considered

- **Chunked `dev.asset` messages.** Each under 4 MB, but the listener, the dev host and the test host would each hold a load's images across messages until its `dev.load` came, with rules for an asset sent without a load, a load naming one never sent, interleaved sessions and a session closing midway. All of that for a payload one process already holds in memory whole.
- **Raising the cap for every message.** Frames, host events and plugin calls have no reason to grow, and the sandbox bridge's 4 MB per call (§13.2) is the same number for a reason.

## Consequences

- A session may hold one 76 MiB message in memory at a time: at most 8 sessions (§13.4), from processes that already hold the developer's token.
- The test host and the dev host read the same cap from `Envelope::parse`.
- NOT-111's size check in `packages/cli/src/app.ts` now uses 72 MiB.
