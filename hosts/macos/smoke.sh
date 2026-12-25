#!/usr/bin/env bash
# The app's smoke test (T-1302): builds notcho.app with Xcode from project.yml, then checks that it
# is a menu-bar-only app that launches, reaches the core and keeps running.
set -euo pipefail

macos="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
derived="$macos/build/DerivedData"
app="$derived/Build/Products/Debug/notcho.app"

bash "$macos/NotchoCoreFFI/build.sh"
xcodegen generate --quiet --spec "$macos/project.yml"
# The debug core is built for this Mac's architecture only.
# Under a bundle id of its own: the App Sandbox gives the app its container, by bundle id, whatever
# the home, so this leaves a user's notcho data alone.
id=dev.notchonotcho.notcho.smoke
xcodebuild -quiet -project "$macos/notcho.xcodeproj" -scheme notcho -configuration Debug \
  -destination "platform=macOS,arch=$(uname -m)" -derivedDataPath "$derived" build PRODUCT_BUNDLE_IDENTIFIER="$id"

[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleName' "$app/Contents/Info.plist")" == "notcho" ]]
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Contents/Info.plist")" == "$id" ]]
# The App Sandbox, with only the entitlements spec §13.5 lists (and the debugger's, in a debug build).
entitlements="$(codesign -d --entitlements - --xml "$app" 2>/dev/null | plutil -convert json -o - - | tr -d '{}' | tr , '\n' | sort | tr '\n' ' ')"
[[ "$entitlements" == '"com.apple.security.app-sandbox":true "com.apple.security.files.user-selected.read-only":true "com.apple.security.get-task-allow":true "com.apple.security.network.client":true "com.apple.security.network.server":true ' ]] || {
  echo "unexpected entitlements: $entitlements"
  exit 1
}
[[ "$(/usr/libexec/PlistBuddy -c 'Print :LSUIElement' "$app/Contents/Info.plist")" == "true" ]]
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleDocumentTypes:0:LSItemContentTypes:0' "$app/Contents/Info.plist")" == "dev.notchonotcho.notchoplugin" ]]
# The Info.plist text from InfoPlist.xcstrings (spec §15.6).
strings="$app/Contents/Resources/en.lproj/InfoPlist.strings"
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleDisplayName' "$strings")" == "notcho" ]]
[[ "$(/usr/libexec/PlistBuddy -c 'Print :notcho\ plugin' "$strings")" == "notcho plugin" ]]
# The licences and the third-party notices (spec §22), as in the repository.
for file in LICENSE-MIT LICENSE-APACHE THIRD_PARTY_NOTICES; do
  cmp -s "$macos/../../$file" "$app/Contents/Resources/$file" || {
    echo "$file isn't in the app, or differs"
    exit 1
  }
done
# The bundled Focus, packed by the build (spec §15.6).
grep -q '"id": *"dev.notcho.examples.focus"' <<<"$(unzip -p "$app/Contents/Resources/Plugins/focus.notchoplugin" notcho.json)"

log="$(mktemp)"
# The smoke app's container, emptied of what an earlier run left: a first launch past the
# onboarding, so the app offers the bundled Focus at once.
home="$HOME/Library/Containers/$id/Data"
data="$home/Library/Application Support/$id"
rm -rf "$data" "$home/Library/Logs/$id"
mkdir -p "$data"
echo '{"onboarded":true}' >"$data/settings.json"
"$app/Contents/MacOS/notcho" >"$log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; rm -rf "$log" "$data" "$home/Library/Logs/$id"' EXIT
for _ in $(seq 300); do
  grep -q '^notcho launched' "$log" && break
  sleep 0.1
done
grep '^notcho launched' "$log" || {
  cat "$log"
  exit 1
}
# The core read the bundled Focus and asks for its permissions (spec §15.6): the permission prompt,
# a modal panel (window level 8), is on screen within 10 s, nothing is logged against Focus, and
# nothing is installed before the user answers, which this test can't.
swift - "$pid" <<'SWIFT' || {
import CoreGraphics
import Foundation

let pid = Int32(CommandLine.arguments[1])!
for _ in 0..<100 {
    let windows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]] ?? []
    if windows.contains(where: { $0[kCGWindowOwnerPID as String] as? Int32 == pid && $0[kCGWindowLayer as String] as? Int == 8 }) { exit(0) }
    Thread.sleep(forTimeInterval: 0.1)
}
exit(1)
SWIFT
  echo "no permission prompt for the bundled Focus"
  cat "$log"
  exit 1
}
logged="$home/Library/Logs/$id/notcho.log"
if grep -qi 'bundled' "$logged" 2>/dev/null; then
  cat "$logged"
  exit 1
fi
[[ ! -e "$data/plugins/dev.notcho.examples.focus" ]] || {
  echo "Focus was installed without asking"
  exit 1
}
sleep 1
kill -0 "$pid"
echo "the app launched and keeps running"
