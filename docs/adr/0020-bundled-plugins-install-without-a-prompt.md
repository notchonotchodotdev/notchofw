# 0020. Bundled plugins install without a prompt, once per version

- **Status:** Accepted
- **Date:** 2026-12-25
- **Ticket:** NOT-150 (T-1607)

## Context

The app bundles Focus and enables it on first launch (spec §15.6). Every other install asks the user for each permission (§12.3). A prompt for a plugin the user didn't choose, beside the onboarding that says it is installed, reads as an error, and the smoke test can't answer it. The app also has to know, at each launch and after each update, whether to install Focus again: a user who uninstalled it must not get it back.

## Decision

A bundled plugin goes through the installer's checks and commit, but the core answers its prompt: every permission it asks for on a first install; on an update, the grants it still asks for that the user kept, as an update's prompt pre-ticks them. The user revokes them in Settings → Plugins as for any plugin. The core remembers, per bundled id, the last version it offered, in `bundled.json` beside the registry: a version is offered once, and only when it is newer than the last one. The first installs unless that version or a later one is installed; a later one only updates an older one still installed. A failed install isn't remembered, so it is tried again at the next launch.

## Alternatives considered

- **The normal prompt.** Honest about permissions, but a first launch would open a permission sheet next to the onboarding, and a declined or unanswered prompt leaves no clear rule for the next launch.
- **Remembering in the settings file.** One file fewer, but deleting the settings (the app's only reset) would reinstall a plugin the user removed.
- **Remembering only the id.** Then an app update couldn't update the bundled plugin.

## Consequences

- A permission a newer bundled version newly asks for isn't granted on update; the user grants it in Settings → Plugins.
- Only code the app ships is installed this way: `Core::install_bundled` is the app's own call, never a package the user opens.
