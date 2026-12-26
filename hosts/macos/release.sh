#!/usr/bin/env bash
# Builds the release notcho.app (spec §22): universal (arm64 + x86_64, ADR 0006), signed, in
# <out>/notcho-<version>.dmg. The release workflow runs it on a `v*` tag.
#
#   release.sh <version> <out>
#
# With SIGN_IDENTITY set (a Developer ID Application identity in the keychain) the app and the DMG
# are signed with it and a secure timestamp; without it they are signed ad hoc, which a dry run uses.
# With NOTARY_KEY, NOTARY_KEY_ID and NOTARY_ISSUER set (an App Store Connect API key) the DMG is
# then notarized and stapled.
set -euo pipefail

version="$1"
out="$2"
macos="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
derived="$macos/build/Release"
app="$derived/Build/Products/Release/notcho.app"
dmg="$out/notcho-$version.dmg"
identity="${SIGN_IDENTITY:--}"

bash "$macos/NotchoCoreFFI/build.sh" --release
bash "$macos/generate.sh"
signing=(CODE_SIGN_IDENTITY="$identity")
if [[ "$identity" != - ]]; then
  signing+=(DEVELOPMENT_TEAM="${APPLE_TEAM_ID:?APPLE_TEAM_ID is needed to sign}" OTHER_CODE_SIGN_FLAGS=--timestamp)
fi
# CFBundleShortVersionString takes numbers only: a prerelease's suffix stays in the DMG's name.
xcodebuild -quiet -project "$macos/notcho.xcodeproj" -scheme notcho -configuration Release \
  -onlyUsePackageVersionsFromResolvedFile -destination 'generic/platform=macOS' -derivedDataPath "$derived" build \
  ARCHS='arm64 x86_64' ONLY_ACTIVE_ARCH=NO MARKETING_VERSION="${version%%-*}" \
  CURRENT_PROJECT_VERSION="${GITHUB_RUN_NUMBER:-1}" "${signing[@]}"

# Any chip (NOT-262): the app and the core library it links both hold both slices.
for file in "$app/Contents/MacOS/notcho" "$macos"/NotchoCoreFFI/build/NotchoCoreRust.xcframework/*/libnotcho_ffi.a; do
  archs=" $(lipo -archs "$file") "
  [[ "$archs" == *" arm64 "* && "$archs" == *" x86_64 "* ]] || {
    echo "$file is not universal:$archs"
    exit 1
  }
done
codesign --verify --strict --deep "$app"

staging="$(mktemp -d)"
trap 'rm -rf "$staging"' EXIT
cp -R "$app" "$staging/"
ln -s /Applications "$staging/Applications"
mkdir -p "$out"
hdiutil create -quiet -ov -volname notcho -srcfolder "$staging" -fs HFS+ -format UDZO "$dmg"
codesign --sign "$identity" --timestamp "$dmg"

if [[ -n "${NOTARY_KEY:-}" ]]; then
  xcrun notarytool submit "$dmg" --key "$NOTARY_KEY" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER" --wait
  xcrun stapler staple "$dmg"
  spctl --assess --type open --context context:primary-signature "$dmg"
fi
echo "$dmg"
