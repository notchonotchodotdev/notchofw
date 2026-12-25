# 0016. Answer requests of an unknown type

- **Status:** Accepted
- **Date:** 2026-12-24
- **Ticket:** NOT-325 (T-1804c)

## Context

Spec §14.2 said unknown message types are logged and ignored, requests among them. Within 1.x a newer peer may send a request type this version lacks (say `dev.profile` to an older app); with no answer it waits its full request timeout (5 s, or `notcho dev --app`'s 5 minutes) to learn what this side could have said at once. Messages without an `id` expect no answer, so ignoring them stays right.

## Decision

We will answer a request (a message with an `id`) of a type this version doesn't know with `error` `unknown-type` and its `requestId`; the connection stays open. `Envelope::parse` refuses it as `WireError::UnknownType`, and every server of §14.2 (the developer connection, the simulator's devserver, the test host and the dev host) answers a refused envelope with the request's id whenever its JSON has a string one (`wire::request_id`), so the answer can be paired. A message of an unknown type without an `id` is still logged and ignored. The forward-compatibility corpus (`future-sdk.json`) now expects `unknown-type` for an unknown request.

## Alternatives considered

- **Keep ignoring it.** Simple, but a newer client can only tell an old peer from a slow one by its timeout.
- **Close the connection.** Loses the session (and, for the developer connection, unloads its plugins) for something the peer can work around.
- **Answer with `invalid-payload`.** The payload isn't the problem; a code of its own lets a client fall back on purpose.

## Consequences

- A newer client can send a new request and fall back when answered `unknown-type`, without a version bump; `hello` still decides the protocol version.
- A request of a known type a side doesn't serve (for example `test.*` sent to the simulator or the developer connection, or anything but `dev.load` to the dev host) is answered too, with `unserved-type` and its `requestId` (NOT-367, `wire::unserved`), so a client can tell a wrong peer from an older one; `cancel` stays unanswered, since its `id` names the request it cancels.
- Spec §13.4 and §14.2 change; clients that answer nothing (the simulator's page, `@notcho/test`) are unaffected.
