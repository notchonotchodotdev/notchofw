#!/usr/bin/env bash
# Builds what NotchoCoreFFI wraps (ADR 0006): the core as a static library in an XCFramework, and
# the Swift bindings generated from that library. Both are build output, ignored by git.
#
#   build.sh            this Mac's architecture, debug: for the tests
#   build.sh --release  arm64 and x86_64 merged with lipo: for the app
set -euo pipefail

package="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$package/../../.." && pwd)"
target="${CARGO_TARGET_DIR:-$root/target}"
out="$package/build"
sources="$package/Sources/NotchoCoreFFI/generated"
export MACOSX_DEPLOYMENT_TARGET=14.0

cd "$root"
if [[ "${1:-}" == "--release" ]]; then
  cargo build --quiet --release -p notcho-ffi --lib --target aarch64-apple-darwin --target x86_64-apple-darwin
  mkdir -p "$target/universal"
  library="$target/universal/libnotcho_ffi.a"
  lipo -create -output "$library" \
    "$target/aarch64-apple-darwin/release/libnotcho_ffi.a" \
    "$target/x86_64-apple-darwin/release/libnotcho_ffi.a"
else
  cargo build --quiet -p notcho-ffi --lib
  library="$target/debug/libnotcho_ffi.a"
fi

rm -rf "$out" "$sources"
mkdir -p "$out/headers" "$sources"
bindgen=(cargo run --quiet -p notcho-ffi --features bindgen --bin uniffi-bindgen-swift --)
"${bindgen[@]}" --swift-sources "$library" "$sources"
"${bindgen[@]}" --headers "$library" "$out/headers"
"${bindgen[@]}" --modulemap --module-name NotchoCoreRust --modulemap-filename module.modulemap \
  --link-frameworks Security --link-frameworks CoreFoundation --link-frameworks SystemConfiguration \
  "$library" "$out/headers"
# Generated code isn't formatted or linted (spec §3).
printf '*\n' >"$sources/.swift-format-ignore"
xcodebuild -create-xcframework -library "$library" -headers "$out/headers" \
  -output "$out/NotchoCoreRust.xcframework" >/dev/null
