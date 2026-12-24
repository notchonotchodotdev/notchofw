#!/usr/bin/env bash
# The app's smoke test (T-1302): builds Notcho.app with Xcode from project.yml, then checks that it
# is a menu-bar-only app that launches, reaches the core and keeps running.
set -euo pipefail

macos="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
derived="$macos/build/DerivedData"
app="$derived/Build/Products/Debug/Notcho.app"

bash "$macos/NotchoCoreFFI/build.sh"
xcodegen generate --quiet --spec "$macos/project.yml"
# The debug core is built for this Mac's architecture only.
xcodebuild -quiet -project "$macos/Notcho.xcodeproj" -scheme Notcho -configuration Debug \
  -destination "platform=macOS,arch=$(uname -m)" -derivedDataPath "$derived" build

[[ "$(/usr/libexec/PlistBuddy -c 'Print :LSUIElement' "$app/Contents/Info.plist")" == "true" ]]
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleDocumentTypes:0:LSItemContentTypes:0' "$app/Contents/Info.plist")" == "dev.notchonotcho.notchoplugin" ]]
# The Info.plist text from InfoPlist.xcstrings (spec §15.6).
strings="$app/Contents/Resources/en.lproj/InfoPlist.strings"
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleDisplayName' "$strings")" == "Notcho" ]]
[[ "$(/usr/libexec/PlistBuddy -c 'Print :Notcho\ Plugin' "$strings")" == "Notcho Plugin" ]]

log="$(mktemp)"
"$app/Contents/MacOS/Notcho" >"$log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; rm -f "$log"' EXIT
for _ in $(seq 300); do
  grep -q '^Notcho launched' "$log" && break
  sleep 0.1
done
grep '^Notcho launched' "$log" || {
  cat "$log"
  exit 1
}
sleep 1
kill -0 "$pid"
echo "the app launched and keeps running"
