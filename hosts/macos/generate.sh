#!/usr/bin/env bash
# Writes notcho.xcodeproj from project.yml with XcodeGen, then gives it the app's package pins,
# hosts/macos/Package.resolved (NOT-513). Without a resolved file of its own, Xcode writes the app's
# pins (Sparkle's among them) into NotchoHostKit/Package.resolved, which is SwiftPM's view of
# NotchoHostKit alone, so the two tools rewrote each other's file. Build with
# -onlyUsePackageVersionsFromResolvedFile, so a pin that's missing fails the build; to change one,
# resolve with `xcodebuild -resolvePackageDependencies` and copy the project's file back here.
set -euo pipefail

macos="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
xcodegen generate --quiet --spec "$macos/project.yml"
mkdir -p "$macos/notcho.xcodeproj/project.xcworkspace/xcshareddata/swiftpm"
cp "$macos/Package.resolved" "$macos/notcho.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/Package.resolved"
