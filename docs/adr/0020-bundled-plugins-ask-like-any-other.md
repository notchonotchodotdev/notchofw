# 0020. Bundled plugins ask like any other, once per version

- **Status:** Accepted
- **Date:** 2026-12-25
- **Ticket:** NOT-150 (T-1607)

## Context

The app bundles Focus and offers it on first launch (spec §15.6). Every install asks the user for each permission (§12.3). The app also has to know, at each launch and after each update, whether to offer Focus again: a user who uninstalled it, or said no to it, must not be asked again and again.

## Decision

A bundled plugin goes through the installer like a package the user opened, prompt included: on a first install nothing is pre-ticked; on an update the grants the user kept that it still asks for are, and a permission it newly asks for isn't. The prompt follows the onboarding: the app offers its bundled plugins once the user is onboarded.

The core remembers, per bundled id, the last version it offered, in `bundled.json` beside the registry, once the user answers: a version is offered once, and only when it is newer than the last one. The first is offered unless that version or a later one is installed; a later one only updates an older one still installed. Declining the prompt counts as an uninstall: neither that version nor a later one is offered again. A prompt left unanswered (it times out after 10 minutes, or the app quits first) isn't an answer, so the version is offered again at the next launch; so is one whose install fails.

## Alternatives considered

- **Install without the prompt, granting what it asks for.** No permission sheet beside the onboarding, but the one install that never asks is the one the user didn't choose, and it skips the rule that the user grants every permission.
- **Offer a declined plugin again at every launch.** The user's "no" would come back each time the app starts.
- **Remember the version when the prompt is raised.** Quitting before answering would lose Focus for good.
- **Remembering in the settings file.** One file fewer, but deleting the settings (the app's only reset) would offer a plugin the user removed again.
- **Remembering only the id.** Then an app update couldn't update the bundled plugin.

## Consequences

- A user who declines Focus gets it back only from its package; the app doesn't offer it again.
- Answers are matched to the offer by plugin id: an install of the same plugin the user opens while the bundled prompt is waiting answers the offer too.
- `Core::install_bundled` is the app's own call, never a package the user opens; it asks as `install` does.
