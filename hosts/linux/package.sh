#!/usr/bin/env bash
# Packages the Linux app (spec §22, ADR 0026) as a .deb and an AppImage, for this machine's
# architecture:
#   package.sh <version> <cargo release folder> <out folder>
# The release folder holds `notcho-linux` and the `package` example, both built for this machine.
# APPIMAGETOOL and APPIMAGE_RUNTIME name appimagetool and the runtime it embeds; UPDATE_INFORMATION,
# when set, goes into the AppImage, with its .zsync written beside it.
# Needs dpkg-dev (dpkg-shlibdeps), patchelf, bun (to pack Focus), and zsync with UPDATE_INFORMATION.
set -euo pipefail

version=$1
release=$2
out=$3
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
root="$work/root"
appdir="$work/notcho.AppDir"
program=usr/lib/notcho/notcho
arch="$(dpkg --print-architecture)"
machine="$(uname -m)"

install -Dm755 "$release/notcho-linux" "$root/$program"
# Focus, which the app offers once the user is onboarded (spec §15.6), beside it in Plugins/.
bash "$repo/hosts/pack-focus.sh" "$root/usr/lib/notcho/Plugins"
for file in LICENSE-MIT LICENSE-APACHE THIRD_PARTY_NOTICES; do
  install -Dm644 "$repo/$file" "$root/usr/share/doc/notcho/$file"
done

# The system libraries it links, as Debian's packages name them; dpkg-shlibdeps wants a debian/control.
mkdir -p "$work/debian"
touch "$work/debian/control"
depends="$(cd "$work" && dpkg-shlibdeps -O "$root/$program" | sed -n 's/^shlibs:Depends=//p')"

# The control file, desktop entry, MIME type, icon and copyright, from the app's own (`package`).
mkdir -p "$appdir" "$out"
deb="$("$release/examples/package" "$version" "$arch" "$depends" "$root" "$appdir")"
chmod -R u=rwX,go=rX "$root"
dpkg-deb --root-owner-group --build "$root" "$out/$deb"

# The AppImage: the same files, with gtk4-layer-shell (MIT) beside the app and its copyright, since
# not every distribution has it. GTK and the libraries it uses stay the system's (ADR 0026).
cp -a "$root/usr" "$appdir/"
layer_shell="$(ldd "$appdir/$program" | awk '/libgtk4-layer-shell/ { print $3 }')"
cp "$layer_shell" "$appdir/usr/lib/notcho/"
cp /usr/share/doc/libgtk4-layer-shell0/copyright "$appdir/usr/share/doc/notcho/gtk4-layer-shell.copyright"
# shellcheck disable=SC2016 # $ORIGIN is for the dynamic linker, not the shell.
patchelf --set-rpath '$ORIGIN' "$appdir/$program"
ln -s "$program" "$appdir/AppRun"
update=()
if [ -n "${UPDATE_INFORMATION:-}" ]; then update=(--updateinformation "$UPDATE_INFORMATION"); fi
(cd "$out" && ARCH="$machine" APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" --no-appstream \
  --runtime-file "$APPIMAGE_RUNTIME" "${update[@]}" "$appdir" "notcho-$version-$machine.AppImage")
