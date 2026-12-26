#!/usr/bin/env bash
# Writes @notcho/app-macos (spec §22), the host template `notcho build --app` copies, from a built
# notcho.app: the release workflow runs it on the release app, beside the DMG.
#
#   app-template.sh <notcho.app> <out>
#
# <out> gets notcho.app without what only notcho.app has (the bundled Focus, the .notchoplugin
# type it owns, its asset-catalog icon and localized display name), with an XML Info.plist the CLI
# rewrites on any OS, and without its symlinks (Sparkle.framework's), which npm can't pack;
# SYMLINKS, a `<link>\t<target>` line for each, which the CLI makes again in the copy;
# notcho.entitlements, which the CLI signs the developer's app with; and SHA256SUMS of them all,
# which the CLI checks the fetched copy against.
set -euo pipefail

app="$1"
out="$2"
macos="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
template="$out/notcho.app"

mkdir -p "$out"
rm -rf "$template"
cp -R "$app" "$template"
# npm packs no symlinks, so they are listed and taken out, and the CLI makes them again.
(cd "$out" && find notcho.app -type l | LC_ALL=C sort | while read -r link; do
  printf '%s\t%s\n' "$link" "$(readlink "$link")"
done) >"$out/SYMLINKS"
find "$template" -type l -delete
plist="$template/Contents/Info.plist"
plutil -convert xml1 "$plist"
for key in CFBundleIconName CFBundleDocumentTypes UTExportedTypeDeclarations; do
  plutil -remove "$key" "$plist" 2>/dev/null || true
done
rm -rf "$template/Contents/Resources/Plugins" "$template"/Contents/Resources/*.lproj/InfoPlist.strings
cp "$macos/NotchoHost/notcho.entitlements" "$out/notcho.entitlements"
(cd "$out" && find notcho.app notcho.entitlements SYMLINKS -type f -print0 | LC_ALL=C sort -z | xargs -0 shasum -a 256 >SHA256SUMS)
echo "$out"
