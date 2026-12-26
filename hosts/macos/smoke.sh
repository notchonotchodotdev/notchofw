#!/usr/bin/env bash
# The app's smoke test (T-1302): builds notcho.app with Xcode from project.yml, then checks that it
# is a menu-bar-only app that launches, reaches the core and keeps running.
set -euo pipefail

macos="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
derived="$macos/build/DerivedData"
app="$derived/Build/Products/Debug/notcho.app"

# What git tracks, before the build: building mustn't change it (NOT-513).
tracked="$(git -C "$macos" status --porcelain --untracked-files=no)"
bash "$macos/NotchoCoreFFI/build.sh"
bash "$macos/generate.sh"
# The debug core is built for this Mac's architecture only.
# Under a bundle id of its own: the App Sandbox gives the app its container, by bundle id, whatever
# the home, so this leaves a user's notcho data alone.
id=dev.notchonotcho.notcho.smoke
xcodebuild -quiet -project "$macos/notcho.xcodeproj" -scheme notcho -configuration Debug -onlyUsePackageVersionsFromResolvedFile \
  -destination "platform=macOS,arch=$(uname -m)" -derivedDataPath "$derived" build PRODUCT_BUNDLE_IDENTIFIER="$id"
[[ "$(git -C "$macos" status --porcelain --untracked-files=no)" == "$tracked" ]] || {
  echo "the build changed tracked files:"
  git -C "$macos" status --porcelain --untracked-files=no
  exit 1
}

[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleName' "$app/Contents/Info.plist")" == "notcho" ]]
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Contents/Info.plist")" == "$id" ]]
# The App Sandbox, with only the entitlements spec §13.5 lists (and the debugger's, in a debug build).
entitlements="$(codesign -d --entitlements - --xml "$app" 2>/dev/null | plutil -convert json -o - - | tr -d '{}' | tr , '\n' | sort | tr '\n' ' ')"
[[ "$entitlements" == '"com.apple.security.app-sandbox":true "com.apple.security.files.user-selected.read-only":true "com.apple.security.get-task-allow":true "com.apple.security.network.client":true "com.apple.security.network.server":true "com.apple.security.temporary-exception.files.home-relative-path.read-write":["\/Library\/Application Support\/dev.notchonotcho.handoff\/"] ' ]] || {
  echo "unexpected entitlements: $entitlements"
  exit 1
}
[[ "$(/usr/libexec/PlistBuddy -c 'Print :LSUIElement' "$app/Contents/Info.plist")" == "true" ]]
# The notcho runtime's version, which a standalone app keeps beside its own (spec §15.8).
runtime="$(/usr/libexec/PlistBuddy -c 'Print :NotchoRuntimeVersion' "$app/Contents/Info.plist")"
[[ "$runtime" == "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist")" ]]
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
# Sparkle 2, which a standalone app updates itself with (spec §15.8), embedded with its installer service.
[[ -d "$app/Contents/Frameworks/Sparkle.framework/Versions/B/XPCServices/Installer.xpc" ]] || {
  echo "Sparkle.framework isn't embedded in the app"
  exit 1
}
# The bundled Focus, packed by the build (spec §15.6).
grep -q '"id": *"dev.notcho.examples.focus"' <<<"$(unzip -p "$app/Contents/Resources/Plugins/focus.notchoplugin" notcho.json)"

# Whether the app with pid $1 shows a modal panel (window level 8), a permission prompt, within 10 s.
prompted() {
  swift - "$1" <<'SWIFT'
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
}

# Waits for the app logging to $1 to say it launched, and prints the line.
launched() {
  for _ in $(seq 300); do
    grep -q '^notcho launched' "$1" && break
    sleep 0.1
  done
  grep '^notcho launched' "$1" || {
    cat "$1"
    exit 1
  }
}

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
launched "$log"
# The core read the bundled Focus and asks for its permissions (spec §15.6): the permission prompt,
# a modal panel (window level 8), is on screen within 10 s, nothing is logged against Focus, and
# nothing is installed before the user answers, which this test can't.
prompted "$pid" || {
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
kill "$pid"

# A standalone app (spec §15.8): the same build with the single-app config `notcho build --app`
# writes, naming its plugin and its name, under a bundle id and a version of its own, signed again. It has no onboarding: with its plugin
# not installed it asks for its permissions at once, even though the user declined this version before
# (`bundled.json` remembers it; Focus's engines.notcho is checked against the runtime, not the app's
# 7.3.0), and its launch line names it.
single="$macos/build/Pomodoro.app"
sid=dev.notchonotcho.notcho.smoke-single
rm -rf "$single"
cp -R "$app" "$single"
cat >"$single/Contents/Resources/notcho-app.json" <<JSON
{"plugin":"Plugins/focus.notchoplugin","app":{"name":"Pomodoro","bundleId":"$sid","icon":null,"version":"7.3.0","copyright":null,"category":"utilities","minimumSystemVersion":"14.0"}}
JSON
plutil -replace CFBundleIdentifier -string "$sid" "$single/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string 7.3.0 "$single/Contents/Info.plist"
codesign -d --entitlements - --xml "$app" >"$log" 2>/dev/null
codesign --force --sign - --entitlements "$log" "$single"
shome="$HOME/Library/Containers/$sid/Data"
sdata="$shome/Library/Application Support/$sid"
rm -rf "$sdata" "$shome/Library/Logs/$sid"
mkdir -p "$sdata"
focus="$(plutil -extract version raw -o - "$macos/../../examples/focus/notcho.json")"
echo "{\"schemaVersion\":1,\"entries\":{\"dev.notcho.examples.focus\":\"$focus\"}}" >"$sdata/bundled.json"
"$single/Contents/MacOS/notcho" >"$log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; rm -rf "$log" "$data" "$home/Library/Logs/$id" "$sdata" "$shome/Library/Logs/$sid" "$single"' EXIT
grep -q '^notcho launched as Pomodoro:' <<<"$(launched "$log")" || {
  cat "$log"
  exit 1
}
prompted "$pid" || {
  echo "the standalone app didn't ask for its plugin's permissions"
  cat "$log"
  exit 1
}
[[ ! -e "$sdata/settings.json" ]] || ! grep -q '"onboarded": *true' "$sdata/settings.json" || {
  echo "the standalone app was onboarded"
  exit 1
}
sleep 1
kill -0 "$pid"
echo "the standalone app launched and keeps running"

# The hosting handoff (spec §15.8) between two standalone apps, in the shared folder of the real home.
# Pomodoro, started first, hosts: `host.json` names it. A second app, Timer, starts as its guest
# and hands its plugin over; Developer Mode is off at every start (spec §13.4), so Pomodoro refuses
# the unsigned package and Timer logs why. Killed, Pomodoro lets Timer take over.
shared="$HOME/Library/Application Support/dev.notchonotcho.handoff"
host_pid() { plutil -extract pid raw -o - "$shared/host.json" 2>/dev/null || true; }
# Waits up to 10 s for `host.json` to name the app with pid $1.
hosts() {
  for _ in $(seq 100); do
    [[ "$(host_pid)" == "$1" ]] && return 0
    sleep 0.1
  done
  echo "host.json names $(host_pid), not $1 (does another notcho app hold the lock?)"
  return 1
}
hosts "$pid"
# Ranked by the runtime it embeds, not the app's version.
[[ "$(plutil -extract runtime raw -o - "$shared/host.json")" == "$runtime" ]] || {
  echo "host.json's runtime is $(plutil -extract runtime raw -o - "$shared/host.json"), not notcho's $runtime"
  exit 1
}
guest="$macos/build/Timer.app"
gid=dev.notchonotcho.notcho.smoke-guest
plugin="$(mktemp -d)"
glog="$(mktemp)"
rm -rf "$guest"
cp -R "$app" "$guest"
cat >"$plugin/notcho.json" <<'JSON'
{"schemaVersion":1,"id":"dev.notcho.smoke.timer","name":"Timer","version":"1.0.0","category":"widget","presentation":"on-demand","engines":{"notcho":"^1.0.0"},"permissions":[],"build":{"sdk":"1.0.0","abi":1}}
JSON
echo 'export default {};' >"$plugin/index.js"
(cd "$plugin" && zip -q -X "$guest/Contents/Resources/Plugins/timer.notchoplugin" notcho.json index.js)
cat >"$guest/Contents/Resources/notcho-app.json" <<JSON
{"plugin":"Plugins/timer.notchoplugin","app":{"name":"Timer","bundleId":"$gid","icon":null,"version":"1.0.0","copyright":null,"category":"utilities","minimumSystemVersion":"14.0"}}
JSON
plutil -replace CFBundleIdentifier -string "$gid" "$guest/Contents/Info.plist"
codesign -d --entitlements - --xml "$app" >"$glog" 2>/dev/null
codesign --force --sign - --entitlements "$glog" "$guest"
# Its plugin is installed already, as after its first run, so it hands it over at once.
ghome="$HOME/Library/Containers/$gid/Data"
gdata="$ghome/Library/Application Support/$gid"
rm -rf "$gdata" "$ghome/Library/Logs/$gid"
mkdir -p "$gdata/plugins/dev.notcho.smoke.timer/code/1"
cp "$plugin/notcho.json" "$plugin/index.js" "$gdata/plugins/dev.notcho.smoke.timer/code/1/"
printf 1 >"$gdata/plugins/dev.notcho.smoke.timer/code/current"
echo '{"schemaVersion":1,"entries":{"dev.notcho.smoke.timer":{"enabled":true,"granted":[]}}}' >"$gdata/registry.json"
"$guest/Contents/MacOS/notcho" >"$glog" 2>&1 &
gpid=$!
trap 'kill "$pid" "$gpid" 2>/dev/null || true; rm -rf "$log" "$glog" "$plugin" "$data" "$home/Library/Logs/$id" "$sdata" "$shome/Library/Logs/$sid" "$single" "$gdata" "$ghome/Library/Logs/$gid" "$guest"' EXIT
grep -q '^notcho launched as Timer:' <<<"$(launched "$glog")"
glogged="$ghome/Library/Logs/$gid/notcho.log"
for _ in $(seq 100); do
  grep -q "isn't signed" "$glogged" 2>/dev/null && break
  sleep 0.1
done
grep -q "isn't signed" "$glogged" || {
  echo "the guest wasn't told why its plugin wasn't hosted"
  cat "$glog" "$glogged" 2>/dev/null
  exit 1
}
hosts "$pid"
kill "$pid"
hosts "$gpid"
kill -0 "$gpid"
echo "the second app handed its plugin over, was refused unsigned, and took over from the first"

# A development build (`notcho dev --standalone`, `"development": true`) takes no part in the handoff:
# while Timer hosts, it runs its own plugin, hands nothing over and leaves `host.json` to Timer.
dev="$macos/build/Timer Dev.app"
did=dev.notchonotcho.notcho.smoke-dev
rm -rf "$dev"
cp -R "$guest" "$dev"
echo 'export default { onLoad() { console.log("the development build runs its own plugin"); } };' >"$plugin/index.js"
rm "$dev/Contents/Resources/Plugins/timer.notchoplugin"
(cd "$plugin" && zip -q -X "$dev/Contents/Resources/Plugins/timer.notchoplugin" notcho.json index.js)
cat >"$dev/Contents/Resources/notcho-app.json" <<JSON
{"plugin":"Plugins/timer.notchoplugin","app":{"name":"Timer Dev","bundleId":"$did","icon":null,"version":"1.0.0","copyright":null,"category":"utilities","minimumSystemVersion":"14.0"},"development":true}
JSON
plutil -replace CFBundleIdentifier -string "$did" "$dev/Contents/Info.plist"
dlog="$(mktemp)"
codesign -d --entitlements - --xml "$app" >"$dlog" 2>/dev/null
codesign --force --sign - --entitlements "$dlog" "$dev"
dhome="$HOME/Library/Containers/$did/Data"
ddata="$dhome/Library/Application Support/$did"
rm -rf "$ddata" "$dhome/Library/Logs/$did"
mkdir -p "$ddata/plugins/dev.notcho.smoke.timer/code/1"
cp "$plugin/notcho.json" "$plugin/index.js" "$ddata/plugins/dev.notcho.smoke.timer/code/1/"
printf 1 >"$ddata/plugins/dev.notcho.smoke.timer/code/current"
cp "$gdata/registry.json" "$ddata/registry.json"
"$dev/Contents/MacOS/notcho" >"$dlog" 2>&1 &
dpid=$!
trap 'kill "$pid" "$gpid" "$dpid" 2>/dev/null || true; rm -rf "$log" "$glog" "$dlog" "$plugin" "$data" "$home/Library/Logs/$id" "$sdata" "$shome/Library/Logs/$sid" "$single" "$gdata" "$ghome/Library/Logs/$gid" "$guest" "$ddata" "$dhome/Library/Logs/$did" "$dev"' EXIT
grep -q '^notcho launched as Timer Dev:' <<<"$(launched "$dlog")"
dlogged="$dhome/Library/Logs/$did/notcho.log"
for _ in $(seq 100); do
  grep -q "runs its own plugin" "$dlogged" 2>/dev/null && break
  sleep 0.1
done
grep -q "runs its own plugin" "$dlogged" || {
  echo "the development build didn't run its own plugin"
  cat "$dlog" "$dlogged" 2>/dev/null
  exit 1
}
! grep -q "isn't signed" "$dlogged" || {
  echo "the development build handed its plugin over"
  exit 1
}
hosts "$gpid"
kill -0 "$dpid"
echo "the development build ran its own plugin beside the host"

# notcho.app opened while a standalone app hosts takes part too (spec §15.8, NOT-506): it joins,
# Timer yields, and notcho.app draws the one notch; quit, Timer takes over again.
nlog="$(mktemp)"
"$app/Contents/MacOS/notcho" >"$nlog" 2>&1 &
npid=$!
trap 'kill "$pid" "$gpid" "$dpid" "$npid" 2>/dev/null || true; rm -rf "$log" "$glog" "$dlog" "$nlog" "$plugin" "$data" "$home/Library/Logs/$id" "$sdata" "$shome/Library/Logs/$sid" "$single" "$gdata" "$ghome/Library/Logs/$gid" "$guest" "$ddata" "$dhome/Library/Logs/$did" "$dev"' EXIT
launched "$nlog" >/dev/null
hosts "$npid"
kill -0 "$gpid"
kill "$npid"
hosts "$gpid"
echo "notcho.app joined the standalone host, drew the notch in its place, and handed it back"
