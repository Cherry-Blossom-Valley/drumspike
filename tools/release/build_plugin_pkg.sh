#!/bin/sh
# #511 #993 (the signing Mac, run by the OWNER or by release.sh): the signed and notarized installer package
# of Drum Spike: the DAW plugin and, with --app, the standalone app. Each bundle is its own component with
# its own choice (all on by default), and each works without the others:
#   Drum Spike.app         -> /Applications                                        (only with --app)
#   DrumSpikeAra.aaxplugin -> /Library/Application Support/Avid/Audio/Plug-Ins     (only with --aax)
#   DrumSpikeAra.vst3      -> /Library/Audio/Plug-Ins/VST3
#   DrumSpikeAra.component -> /Library/Audio/Plug-Ins/Components                   (AU)
# No plugin component writes into the app bundle, and the package carries no install script.
#   DRUMSPIKE_SIGN_IDENTITY="Developer ID Application: <name> (<team id>)" \
#   DRUMSPIKE_INSTALLER_IDENTITY="Developer ID Installer: <name> (<team id>)" \
#   DRUMSPIKE_NOTARY_PROFILE=drumspike-notary \
#   tools/release/build_plugin_pkg.sh [--dry-run] [--build] [--arch arm64] [--app <Drum Spike.app>]
#     [--bundle <DrumSpikeAra.vst3>] [--au <DrumSpikeAra.component>] [--aax <DrumSpikeAra.aaxplugin>] [--out <folder>] [--no-vst3] [--no-au]
# --no-vst3 and --no-au (#1021) leave that part out, also when the delivery folder has it.
# The VST3 and AU bundles are the DELIVERY bundles of plugins/ara/check.sh build (.deps/delivery;
# DS_ARA_DEPS moves .deps). The AU is taken from there when it exists and --au names no other. The VST3
# must exist unless --app is given; with --app a missing delivery VST3 is left out, and the script says so.
# The app (signed, notarized and stapled by release.sh) and the AAX bundle arrive already signed: this
# script copies them and NEVER signs or changes them.
# --build runs `plugins/ara/check.sh build` first (the third-party parts of `check.sh deps` must be in
# place). --arch arm64 (or DRUMSPIKE_PLUGIN_ARCHS=arm64) makes an Apple silicon package: each binary must
# contain arm64. The default is universal (each binary arm64 and x86_64). No binary is thinned.
# The output is <out>/Drum-Spike_<version>.pkg with --app, else <out>/Drum-Spike-Plugin_<version>.pkg;
# default target/plugin-pkg. The version is the app version (tauri.conf.json) and must equal
# plugins/ara/Cargo.toml.
# With all three variables: signs the CLAP inside and then the bundle for VST3 and AU (hardened runtime,
# secure timestamp), builds the package with pkgbuild and productbuild, signs it with the installer
# identity, notarizes, staples, and runs check_plugin_pkg.sh (strict) on the result. Without them: an
# UNSIGNED package for a dev machine (check it with check_plugin_pkg.sh --unsigned-ok); release.sh never
# ships that one.
# --dry-run prints every command and runs none of the build, signing, notary or keychain commands.
# The script never reads or prints a credential: it handles only the three names.
set -eu

usage() {
  echo "usage: build_plugin_pkg.sh [--dry-run] [--build] [--arch arm64] [--app <Drum Spike.app>] [--bundle <DrumSpikeAra.vst3>] [--au <DrumSpikeAra.component>] [--aax <DrumSpikeAra.aaxplugin>] [--out <folder>] [--no-vst3] [--no-au]" >&2
  exit 64
}

dry=0
build=0
bundle=""
au=""
aax=""
app=""
out=""
no_vst3=0
no_au=0
archs=${DRUMSPIKE_PLUGIN_ARCHS:-arm64 x86_64}
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) dry=1 ;;
    --build) build=1 ;;
    --no-vst3) no_vst3=1 ;;
    --no-au) no_au=1 ;;
    --bundle) [ $# -ge 2 ] || usage; bundle=$2; shift ;;
    --app) [ $# -ge 2 ] || usage; app=$2; shift ;;
    --au) [ $# -ge 2 ] || usage; au=$2; shift ;;
    --aax) [ $# -ge 2 ] || usage; aax=$2; shift ;;
    --arch) [ $# -ge 2 ] || usage; archs=$2; shift ;;
    --out) [ $# -ge 2 ] || usage; out=$2; shift ;;
    *) usage ;;
  esac
  shift
done

case "$archs" in
  arm64) hostarchs=arm64 ;;
  "arm64 x86_64"|universal) archs="arm64 x86_64"; hostarchs=arm64,x86_64 ;;
  *) echo "unknown plugin architectures '$archs' (arm64, or the default 'arm64 x86_64')" >&2; exit 64 ;;
esac

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
ident=${DRUMSPIKE_SIGN_IDENTITY:-}
inst=${DRUMSPIKE_INSTALLER_IDENTITY:-}
profile=${DRUMSPIKE_NOTARY_PROFILE:-}
version=$(sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' apps/desktop/src-tauri/tauri.conf.json | head -n 1)
crate=$(/usr/bin/awk -F'"' '/^\[package\]/{p=1;next} /^\[/{p=0} p && /^version *=/{print $2; exit}' plugins/ara/Cargo.toml)
[ -n "$version" ] || { echo "no version in tauri.conf.json" >&2; exit 1; }
[ "$crate" = "$version" ] || { echo "the plugin version $crate (plugins/ara/Cargo.toml) is not the app version $version: run tools/release/cut.py bump" >&2; exit 1; }
delivery="${DS_ARA_DEPS:-$root/plugins/ara/.deps}/delivery"
vst3_named=$bundle
[ -n "$bundle" ] || bundle="$delivery/DrumSpikeAra.vst3"
[ -n "$out" ] || out="$root/target/plugin-pkg"
if [ -n "$app" ]; then pkg="$out/Drum-Spike_${version}.pkg"; else pkg="$out/Drum-Spike-Plugin_${version}.pkg"; fi
stage="$out/stage"
log=${DRUMSPIKE_RELEASE_LOG:-$root/target/release-notary.log}
log="${log%.log}-plugin-pkg.log"
idbase=com.cherryblossomvalley.drumspike.ara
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
  echo "== installer package $version: identity $ident, installer $inst, notary profile $profile"
else
  echo "== installer package $version: no signing variables (all three of DRUMSPIKE_SIGN_IDENTITY, DRUMSPIKE_INSTALLER_IDENTITY, DRUMSPIKE_NOTARY_PROFILE): UNSIGNED package"
fi

if [ "$build" = 1 ]; then
  echo "== build the delivery bundle (plugins/ara/check.sh build)"
  step plugins/ara/check.sh build
fi
# the AU default counts only when it is there (a dry run with --build: the build would make it)
if [ "$no_au" = 1 ]; then au=""; elif [ -z "$au" ]; then
  if [ -d "$delivery/DrumSpikeAra.component" ] || { [ "$dry" = 1 ] && [ "$build" = 1 ]; }; then au="$delivery/DrumSpikeAra.component"; fi
fi
# the VST3 is left out only in a package with the app, and only when nobody named or builds one
vst3=1
if [ -n "$app" ] && [ -z "$vst3_named" ] && [ ! -d "$bundle" ] && [ "$build" = 0 ]; then
  vst3=0
  echo "no VST3 in the package: there is no $bundle"
fi
[ "$no_vst3" = 0 ] || vst3=0
if [ "$vst3" = 1 ] && [ "$dry" = 0 ] && [ ! -d "$bundle" ]; then
  echo "no bundle: $bundle (run plugins/ara/check.sh build, or use --build)" >&2
  exit 1
fi
for named in "$au" "$aax" "$app"; do
  if [ "$dry" = 0 ] && [ -n "$named" ] && [ ! -d "$named" ]; then
    echo "no bundle: $named" >&2
    exit 1
  fi
done
kinds=""
[ -z "$app" ] || kinds="app"
[ -z "$aax" ] || kinds="$kinds aax"
[ "$vst3" = 0 ] || kinds="$kinds vst3"
[ -z "$au" ] || kinds="$kinds au"
kinds=${kinds# }

# kind_of <kind>: the bundle, its name in the package, the install location, the choice, the id
kind_of() {
  case "$1" in
    app) src=$app; name="Drum Spike.app"; location=/Applications; title="Drum Spike app"; pkgid=com.cherryblossomvalley.drumspike.app.pkg
      about="The standalone app. It works without the plugins." ;;
    aax) src=$aax; name=DrumSpikeAra.aaxplugin; location="/Library/Application Support/Avid/Audio/Plug-Ins"; title="Plugin for Pro Tools (AAX)"; pkgid=$idbase.aax.pkg
      about="The Drum Spike plugin in Pro Tools. It works without the app." ;;
    vst3) src=$bundle; name=DrumSpikeAra.vst3; location=/Library/Audio/Plug-Ins/VST3; title="Plugin for VST3 hosts"; pkgid=$idbase.pkg
      about="The Drum Spike plugin for hosts that load VST3. It works without the app." ;;
    au) src=$au; name=DrumSpikeAra.component; location=/Library/Audio/Plug-Ins/Components; title="Plugin for Logic (AU)"; pkgid=$idbase.au.pkg
      about="The Drum Spike plugin as an Audio Unit. It works without the app." ;;
  esac
}

# the product definition: one choice for each bundle that is in the package, all on
write_distribution() {
  echo '<?xml version="1.0" encoding="utf-8"?>'
  echo '<installer-gui-script minSpecVersion="2">'
  echo '  <title>Drum Spike</title>'
  echo "  <product id=\"$idbase\" version=\"$version\"/>"
  echo "  <options customize=\"always\" require-scripts=\"false\" hostArchitectures=\"$hostarchs\"/>"
  echo '  <readme file="readme.txt" mime-type="text/plain"/>'
  echo '  <choices-outline>'
  for k in $kinds; do echo "    <line choice=\"$k\"/>"; done
  echo '  </choices-outline>'
  for k in $kinds; do
    kind_of "$k"
    echo "  <choice id=\"$k\" title=\"$title\" description=\"$about\" start_selected=\"true\">"
    echo "    <pkg-ref id=\"$pkgid\"/>"
    echo '  </choice>'
    echo "  <pkg-ref id=\"$pkgid\" version=\"$version\">$k.pkg</pkg-ref>"
  done
  echo '</installer-gui-script>'
}

write_readme() {
  echo "Drum Spike $version"
  echo
  if [ "$archs" = arm64 ]; then
    echo "This installer is for Macs with Apple silicon."
    echo
  fi
  echo "Use Customize to select the parts. Each part works alone."
  echo
  echo "The installer puts these parts on your Mac:"
  for k in $kinds; do
    kind_of "$k"
    echo
    echo "$title"
    echo "  $location/$name"
  done
  echo
  echo "To remove a part, quit the programs that use it. Then move its file to the Trash:"
  for k in $kinds; do
    kind_of "$k"
    echo "  $location/$name"
  done
}

echo "== stage the bundles (each install root holds its bundle and nothing else; architectures: $archs)"
step rm -rf "$stage" "$pkg"
step mkdir -p "$stage/packages" "$out"
for kind in $kinds; do
  kind_of "$kind"
  step mkdir -p "$stage/$kind/root"
  step ditto "$src" "$stage/$kind/root/$name"
done

if [ "$signed" = 1 ]; then
  for kind in $kinds; do
    # the app and the AAX bundle arrive signed and stay as they are
    [ "$kind" != aax ] && [ "$kind" != app ] || continue
    kind_of "$kind"
    echo "== sign the CLAP inside, then $name (hardened runtime, secure timestamp; the inner one first)"
    step codesign --force --options runtime --timestamp -s "$ident" "$stage/$kind/root/$name/Contents/PlugIns/DrumSpikeAra.clap"
    step codesign --force --options runtime --timestamp -s "$ident" "$stage/$kind/root/$name"
    step codesign --verify --deep --strict --verbose=2 "$stage/$kind/root/$name"
  done
fi

echo "== component packages (not relocatable: the installer never updates a copy elsewhere)"
for kind in $kinds; do
  kind_of "$kind"
  plist="$stage/$kind/component.plist"
  step pkgbuild --analyze --root "$stage/$kind/root" "$plist"
  if [ "$dry" = 1 ]; then
    echo "DRY-RUN would run: PlistBuddy adds BundleIsRelocatable false to the bundle of component.plist ($name)"
    [ "$kind" != app ] || echo "DRY-RUN would run: PlistBuddy sets BundleIsVersionChecked false and BundleOverwriteAction upgrade ($name)"
  else
    pb=/usr/libexec/PlistBuddy
    i=0
    while "$pb" -c "Print :$i:RootRelativeBundlePath" "$plist" >/dev/null 2>&1; do
      "$pb" -c "Delete :$i:BundleIsRelocatable" "$plist" >/dev/null 2>&1 || true
      "$pb" -c "Add :$i:BundleIsRelocatable bool false" "$plist"
      if [ "$kind" = app ]; then
        # a reinstall of the same or an older version must replace the app
        "$pb" -c "Delete :$i:BundleIsVersionChecked" "$plist" >/dev/null 2>&1 || true
        "$pb" -c "Add :$i:BundleIsVersionChecked bool false" "$plist"
        "$pb" -c "Delete :$i:BundleOverwriteAction" "$plist" >/dev/null 2>&1 || true
        "$pb" -c "Add :$i:BundleOverwriteAction string upgrade" "$plist"
      fi
      i=$((i + 1))
    done
    [ "$i" = 1 ] || { echo "component.plist of $name names $i bundles (want 1): the analysis found the wrong thing" >&2; exit 1; }
  fi
  step pkgbuild --root "$stage/$kind/root" --component-plist "$plist" --identifier "$pkgid" \
    --version "$version" --install-location "$location" --ownership recommended "$stage/packages/$kind.pkg"
done

echo "== product package (choices: $kinds; hostArchitectures $hostarchs)"
dist="$stage/distribution.xml"
res="$stage/resources"
step mkdir -p "$res"
if [ "$dry" = 1 ]; then
  echo "DRY-RUN would write: $res/readme.txt"
  write_readme
  echo "DRY-RUN would write: $dist"
  write_distribution
else
  write_readme >"$res/readme.txt"
  write_distribution >"$dist"
fi
if [ "$signed" = 1 ]; then
  step productbuild --distribution "$dist" --package-path "$stage/packages" --resources "$res" --sign "$inst" --timestamp "$pkg"
  step pkgutil --check-signature "$pkg"
else
  step productbuild --distribution "$dist" --package-path "$stage/packages" --resources "$res" "$pkg"
fi

if [ "$signed" = 0 ]; then
  step rm -rf "$stage"
  if [ "$dry" = 1 ]; then
    echo "DRY-RUN done. Nothing was built or signed."
  else
    echo "unsigned: $pkg (check it with $checker --unsigned-ok --arch '$archs')"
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
step "$checker" --arch "$archs" "$pkg"
step rm -rf "$stage"
if [ "$dry" = 1 ]; then
  echo "DRY-RUN done. Nothing was built, signed or sent."
else
  shasum -a 256 "$pkg"
  echo "signed and notarized: $pkg"
fi
