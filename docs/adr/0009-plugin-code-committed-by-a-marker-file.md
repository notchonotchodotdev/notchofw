# 0009. Plugin code committed by a marker file

- **Status:** Accepted
- **Date:** 2026-12-23
- **Ticket:** NOT-79 (T-803)

## Context

An install or update must be atomic: a failure at any step, a full disk mid-copy or a crash included, leaves the previous version intact (spec §12.3). A plugin's code is a folder of files (spec §12.1), and no file system replaces a folder atomically. Windows can't rename a folder over one that exists, so "rename the old folder away, rename the new one in" has a moment with no code and a rollback path that can itself fail.

## Decision

We will keep each installed version in a numbered folder, `<root>/<id>/code/<n>/`, and name the installed one in a marker file, `<root>/<id>/code/current`. A replace (the `PluginFiles` port, `DirPluginFiles` adapter):

1. removes anything under `code/` other than `current` and the folder it names (what a crash left);
2. writes the package into folder `<n + 1>`, fsyncing each file;
3. commits by replacing `current` with the shared atomic write (temp file, fsync, rename), the one step that switches versions;
4. removes the old folder, best effort.

A failure in step 2 or 3 removes the new folder and leaves `current` as it was. The grants are stored only after the commit.

## Alternatives considered

- **Rename the old folder away and the new one in.** Two renames with a window between them, and a rollback that needs a third rename to succeed; on a crash there the plugin has no code until something repairs it.
- **A symlink switched atomically.** Not portable: creating symlinks on Windows needs a privilege or developer mode.
- **One file holding the whole package.** Atomic with one rename, but every load would unpack it again.

## Consequences

- Loading reads `current` first; a missing or unreadable marker means nothing is installed.
- A crash at any point leaves the old version or the new one. Leftover folders and `current.tmp` cost disk space until the next install of that plugin.
- Storage lives beside `code/` in `<root>/<id>/`, so replacing code keeps it (spec §12.3, §13.5).

## Amendment: uninstall (NOT-81, T-805)

Uninstalling deletes `<root>/<id>/`, code and storage, and that must be all or nothing too: deleting a folder file by file can stop halfway (a file held open on Windows, say). A remove (`PluginFiles::remove`) therefore:

1. returns at once if `<root>/<id>/` is missing (nothing to delete);
2. clears `<root>/.removed/<id>/`, what a crash in an earlier remove left, because Windows can't rename a folder over one that exists;
3. renames `<root>/<id>/` to `<root>/.removed/<id>/`, the one step that removes the plugin; if it fails (an open file inside, no write access), nothing has changed;
4. deletes `<root>/.removed/<id>/`, best effort.

`.removed` can't be a plugin id (it has an empty segment), so it never collides with a plugin's folder, and it has no `code/current`, so it is never read as an installed plugin. The grants are revoked only after the rename.
