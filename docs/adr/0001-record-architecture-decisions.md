# 0001. Record architecture decisions

- **Status:** Accepted
- **Date:** 2026-12-21
- **Ticket:** NOT-5 (T-005)

## Context

`spec.md` describes what notcho is and how it is built, but not why a choice was made or what was given up for it. Spikes (spec §24) answer open questions, and their answers must outlive the throwaway code. Later contributors, people and agents alike, need that reasoning so they don't reopen settled questions or break assumptions without knowing.

## Decision

We will record each significant decision as an Architecture Decision Record in `docs/adr/`, following Michael Nygard's format, using [template.md](template.md).

- Files are numbered in order: `NNNN-short-title.md`.
- An ADR is written in the same commit as the code and the `spec.md` change it explains.
- Accepted ADRs are not rewritten. A changed decision gets a new ADR, and the old one's status becomes "Superseded by NNNN".
- Every spike ends in an ADR.

A decision is significant when it is hard to reverse, affects more than one component, or settles a question a reasonable person would ask again: a dependency, a protocol or format, a platform API, a process rule.

## Alternatives considered

- **Only `spec.md`:** it says what, not why, and edits erase the history of the reasoning.
- **Ticket notes in OpenBoard:** they hold progress, not lasting design rationale, and live outside the repository.
- **Commit messages:** hard to find, and they can't be updated with a "superseded" link.

## Consequences

- Reviewers can ask "where is the ADR?" for any significant change.
- `spec.md` stays the description of the current design. ADRs hold the history and the reasons.
- Writing an ADR costs a few minutes per decision.
