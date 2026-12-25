#!/usr/bin/env bash
# Packs the Focus example with `notcho pack` into <folder>/focus.notchoplugin, the package the app bundles
# (spec §15.6). The app's Xcode build runs it as a build phase (project.yml), so a failed pack fails the build.
# The pack is deterministic: the same sources give the same bytes.
set -euo pipefail

folder="$1"
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
focus="$repo/examples/focus"
# Xcode's own builds run scripts with a short PATH; bun lives in one of these.
export PATH="$PATH:$HOME/.bun/bin:/opt/homebrew/bin:/usr/local/bin"

# The pack is written beside the project as <id>-<version>.notchoplugin, which git ignores.
rm -f "$focus"/*.notchoplugin
(cd "$focus" && bun "$repo/packages/cli/src/bin.ts" pack)
mkdir -p "$folder"
mv "$focus"/*.notchoplugin "$folder/focus.notchoplugin"
