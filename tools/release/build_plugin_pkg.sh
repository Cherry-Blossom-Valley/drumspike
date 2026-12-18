#!/bin/sh
# #511 (the signing Mac, run by the OWNER or by release.sh): the signed and notarized installer package of the
# DAW plugin (VST3). It installs one thing: the VST3 bundle in /Library/Audio/Plug-Ins/VST3. It writes
# nothing into the app bundle.
#   DRUMSPIKE_SIGN_IDENTITY="Developer ID Application: <name> (<team id>)" \
#   DRUMSPIKE_INSTALLER_IDENTITY="Developer ID Installer: <name> (<team id>)" \
#   DRUMSPIKE_NOTARY_PROFILE=drumspike-notary \
#   tools/release/build_plugin_pkg.sh [--dry-run] [--build] [--bundle <DrumSpikeAra.vst3>] [--out <folder>]
# The bundle is the DELIVERY bundle of plugins/ara/check.sh build (.deps/delivery/DrumSpikeAra.vst3;
# DS_ARA_DEPS moves .deps). --build runs `plugins/ara/check.sh build` first (the third-party parts of
# `check.sh deps` must be in place). The output is <out>/Drum-Spike-Plugin_<version>.pkg, default
# target/plugin-pkg; the version is the app version (tauri.conf.json) and must equal plugins/ara/Cargo.toml.
# With all three variables: signs the CLAP inside and the VST3 (hardened runtime, secure timestamp),
# builds the package with pkgbuild and productbuild, signs it with the installer identity, notarizes,
# staples, and runs check_plugin_pkg.sh (strict) on the result. Without them: an UNSIGNED package for a
# dev machine (check it with check_plugin_pkg.sh --unsigned-ok); release.sh never ships that one.
# --dry-run prints every command and runs none of the build, signing, notary or keychain commands.
# The script never reads or prints a credential: it handles only the three names.
set -eu

usage() {
  echo "usage: build_plugin_pkg.sh [--dry-run] [--build] [--bundle <DrumSpikeAra.vst3>] [--out <folder>]" >&2
  exit 64
}

dry=0
build=0
bundle=""
out=""
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) dry=1 ;;
    --build) build=1 ;;
    --bundle) [ $# -ge 2 ] || usage; bundle=$2; shift ;;
    --out) [ $# -ge 2 ] || usage; out=$2; shift ;;
    *) usage ;;
  esac
  shift
done

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
ident=${DRUMSPIKE_SIGN_IDENTITY:-}
inst=${DRUMSPIKE_INSTALLER_IDENTITY:-}
profile=${DRUMSPIKE_NOTARY_PROFILE:-}
version=$(sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' apps/desktop/src-tauri/tauri.conf.json | head -n 1)
crate=$(/usr/bin/awk -F'"' '/^\[package\]/{p=1;next} /^\[/{p=0} p && /^version *=/{print $2; exit}' plugins/ara/Cargo.toml)
[ -n "$version" ] || { echo "no version in tauri.conf.json" >&2; exit 1; }
[ "$crate" = "$version" ] || { echo "the plugin version $crate (plugins/ara/Cargo.toml) is not the app version $version: run tools/release/cut.py bump" >&2; exit 1; }
[ -n "$bundle" ] || bundle="${DS_ARA_DEPS:-$root/plugins/ara/.deps}/delivery/DrumSpikeAra.vst3"
[ -n "$out" ] || out="$root/target/plugin-pkg"
pkg="$out/Drum-Spike-Plugin_${version}.pkg"
stage="$out/stage"
log=${DRUMSPIKE_RELEASE_LOG:-$root/target/release-notary.log}
log="${log%.log}-plugin-pkg.log"
location=/Library/Audio/Plug-Ins/VST3
pkgid=com.cherryblossomvalley.drumspike.ara.pkg
checker=tools/release/check_plugin_pkg.sh

step() {
  if [ "$dry" = 1 ]; then
    printf 'DRY-RUN would run:'
    for _arg in "$@"; do printf " '%s'" "$_arg"; done
    printf '\n'
  else
    "$@"
  fi
}

signed=0
if [ -n "$ident" ] && [ -n "$inst" ] && [ -n "$profile" ]; then signed=1; fi
if [ "$signed" = 1 ]; then
  echo "== plugin package $version: identity $ident, installer $inst, notary profile $profile"
else
  echo "== plugin package $version: no signing variables (all three of DRUMSPIKE_SIGN_IDENTITY, DRUMSPIKE_INSTALLER_IDENTITY, DRUMSPIKE_NOTARY_PROFILE): UNSIGNED package"
fi

if [ "$build" = 1 ]; then
  echo "== build the delivery bundle (plugins/ara/check.sh build)"
  step plugins/ara/check.sh build
fi
if [ "$dry" = 0 ] && [ ! -d "$bundle" ]; then
  echo "no bundle: $bundle (run plugins/ara/check.sh build, or use --build)" >&2
  exit 1
fi

echo "== stage the bundle (the install root holds the bundle and nothing else)"
step rm -rf "$stage" "$pkg"
step mkdir -p "$stage/root" "$out"
step ditto "$bundle" "$stage/root/DrumSpikeAra.vst3"

if [ "$signed" = 1 ]; then
  echo "== sign the CLAP inside, then the VST3 (hardened runtime, secure timestamp; the inner one first)"
  step codesign --force --options runtime --timestamp -s "$ident" "$stage/root/DrumSpikeAra.vst3/Contents/PlugIns/DrumSpikeAra.clap"
  step codesign --force --options runtime --timestamp -s "$ident" "$stage/root/DrumSpikeAra.vst3"
  step codesign --verify --deep --strict --verbose=2 "$stage/root/DrumSpikeAra.vst3"
fi

echo "== component package (not relocatable: the installer never updates a copy elsewhere)"
step pkgbuild --analyze --root "$stage/root" "$stage/component.plist"
if [ "$dry" = 1 ]; then
  echo "DRY-RUN would run: PlistBuddy adds BundleIsRelocatable false to the bundle of component.plist"
else
  pb=/usr/libexec/PlistBuddy
  i=0
  while "$pb" -c "Print :$i:RootRelativeBundlePath" "$stage/component.plist" >/dev/null 2>&1; do
    "$pb" -c "Delete :$i:BundleIsRelocatable" "$stage/component.plist" >/dev/null 2>&1 || true
    "$pb" -c "Add :$i:BundleIsRelocatable bool false" "$stage/component.plist"
    i=$((i + 1))
  done
  [ "$i" = 1 ] || { echo "component.plist names $i bundles (want 1): the analysis found the wrong thing" >&2; exit 1; }
fi
step pkgbuild --root "$stage/root" --component-plist "$stage/component.plist" --identifier "$pkgid" \
  --version "$version" --install-location "$location" --ownership recommended "$stage/component.pkg"

echo "== product package"
if [ "$signed" = 1 ]; then
  step productbuild --package "$stage/component.pkg" --version "$version" --sign "$inst" --timestamp "$pkg"
  step pkgutil --check-signature "$pkg"
else
  step productbuild --package "$stage/component.pkg" --version "$version" "$pkg"
fi

if [ "$signed" = 0 ]; then
  step rm -rf "$stage"
  if [ "$dry" = 1 ]; then
    echo "DRY-RUN done. Nothing was built or signed."
  else
    echo "unsigned: $pkg (check it with $checker --unsigned-ok)"
  fi
  exit 0
fi

echo "== notarize the package (waits for Apple; log: $log)"
if [ "$dry" = 1 ]; then
  step xcrun notarytool submit "$pkg" --keychain-profile "$profile" --wait
else
  mkdir -p "$(dirname "$log")"
  xcrun notarytool submit "$pkg" --keychain-profile "$profile" --wait 2>&1 | tee "$log"
  if ! grep -q 'status: Accepted' "$log"; then
    id=$(sed -n 's/^ *id: *\([0-9a-f-]*\).*/\1/p' "$log" | head -n 1)
    echo "notarization was not accepted ($pkg). Apple's reason:" >&2
    if [ -n "$id" ]; then xcrun notarytool log "$id" --keychain-profile "$profile" >&2 || true; fi
    exit 1
  fi
fi
echo "== staple and validate"
step xcrun stapler staple "$pkg"
step xcrun stapler validate "$pkg"
step spctl -a -t install -vv "$pkg"
echo "== check the package (strict)"
step "$checker" "$pkg"
step rm -rf "$stage"
if [ "$dry" = 1 ]; then
  echo "DRY-RUN done. Nothing was built, signed or sent."
else
  shasum -a 256 "$pkg"
  echo "signed and notarized: $pkg"
fi
