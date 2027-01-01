#!/bin/sh
# P3-8b, P3-10, P3-11, #1021 (the Apple silicon Mac, run by the OWNER): one signed and notarized installer,
# Drum-Spike_<version>.pkg (the app and the DAW plugin choices), and optionally the GitHub Release.
# A release has no disk image.
#   DRUMSPIKE_SIGN_IDENTITY="Developer ID Application: <name> (<team id>)" \
#   DRUMSPIKE_INSTALLER_IDENTITY="Developer ID Installer: <name> (<team id>)" \
#   DRUMSPIKE_NOTARY_PROFILE=drumspike-notary \
#   apps/desktop/scripts/release.sh [--dry-run] [--arch arm64|x86_64|both] [--publish | --publish-only] [--draft] [--replace]
#   apps/desktop/scripts/release.sh --print-archs
# The architectures of a release are in one file, release-archs next to this script ("arm64", or
# "arm64 x86_64"; arm64 = Apple silicon, x86_64 = Intel). DRUMSPIKE_RELEASE_ARCHS overrides the file (tests,
# manual runs). --print-archs prints the checked list and does nothing else (release.yml reads it).
# --arch: default both = every listed architecture (build-dmg.sh --arch); an unlisted one is refused.
# #1021: the installer holds the Apple silicon app. There is no Intel installer: a signed run that
# builds both architectures or publishes with x86_64 listed stops. "--arch x86_64" without --publish
# builds and notarizes the Intel .app only.
# Without DRUMSPIKE_SIGN_IDENTITY or DRUMSPIKE_NOTARY_PROFILE: builds the ad hoc .dmg files for local
# use and prints "unsigned: B1/B2 missing". These are never released.
# With both: checks them (read-only queries), builds and signs the .app with the hardened runtime,
# notarizes, staples and checks it, then builds the installer with tools/release/build_plugin_pkg.sh
# (signed, notarized, stapled, strict check). --dry-run prints every command and runs none of the build,
# signing, notary, keychain or gh commands. The script never reads or prints a credential: it handles
# only the names.
# #1021 DRUMSPIKE_INSTALLER_PARTS (default "app vst3 au aax") names the parts; "app" gives an app-only
# installer. The app is built and checked first. A listed part that fails stops the run with the part
# and the value for a rerun without it; no part is left out silently.
#   vst3, au: plugins/ara/check.sh build ("check.sh deps" once before; DS_ARA_DEPS, an absolute path,
#             moves plugins/ara/.deps)
#   aax:      a bundle from outside the repository, already signed, at the release version:
#             DRUMSPIKE_AAX_BUNDLE=<path>, or DRUMSPIKE_AAX_COMMAND=<executable that prints the path of
#             a signed bundle built for the current source>
# DRUMSPIKE_INSTALLER_DIR moves the folder of the installer (default target/installer).
# P3-10: --publish runs after the installer: tag v<version> (tauri.conf.json) and a GitHub Release
# through the owner's gh login with the .pkg, SHA256SUMS and short notes.
# --publish-only does the same with the installer that an earlier run notarized (it checks it).
# The script stops when the tag or the release exists; --replace deletes the old release and tag first.
# --draft (P4-41, with --publish or --publish-only): the release is created as a draft, visible only to collaborators;
#   the owner publishes it in GitHub. A tag that already exists on origin at HEAD (the tag that started the
#   release workflow) is then not an error; a tag at another commit still is.
# Agents run only --dry-run.
set -eu

usage() {
  echo "usage: release.sh [--dry-run] [--arch arm64|x86_64|both] [--publish | --publish-only] [--draft] [--replace] | --print-archs" >&2
  exit 64
}

dry=0
arch=both
publish=0
build=1
replace=0
draft=0
exists=0
print_archs=0
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) dry=1 ;;
    --arch) [ $# -ge 2 ] || usage; arch=$2; shift ;;
    --publish) publish=1 ;;
    --publish-only) publish=1; build=0 ;;
    --replace) replace=1 ;;
    --draft) draft=1 ;;
    --print-archs) print_archs=1 ;;
    *) usage ;;
  esac
  shift
done
# The one switch. Unset variable: the file. A set but empty variable is an empty list, an error.
if [ -n "${DRUMSPIKE_RELEASE_ARCHS+set}" ]; then
  listed=$DRUMSPIKE_RELEASE_ARCHS
else
  listed=$(cat "$(dirname "$0")/release-archs")
fi
has_arm=0
has_intel=0
set -f
for a in $listed; do
  case "$a" in
    arm64) has_arm=1 ;;
    x86_64) has_intel=1 ;;
    *) echo "release architectures: unknown value '$a' (arm64, x86_64)" >&2; exit 64 ;;
  esac
done
set +f
[ "$has_arm" = 1 ] || { echo "release architectures: arm64 must be listed (got '$listed')" >&2; exit 64; }
listed=arm64
[ "$has_intel" = 0 ] || listed="arm64 x86_64"
if [ "$print_archs" = 1 ]; then echo "$listed"; exit 0; fi
# #1021: the parts of the installer, in the order of the choices
p_app=0 p_vst3=0 p_au=0 p_aax=0
set -f
for p in ${DRUMSPIKE_INSTALLER_PARTS:-app vst3 au aax}; do
  case "$p" in
    app) p_app=1 ;;
    vst3) p_vst3=1 ;;
    au) p_au=1 ;;
    aax) p_aax=1 ;;
    *) echo "DRUMSPIKE_INSTALLER_PARTS: unknown part '$p' (app, vst3, au, aax)" >&2; exit 64 ;;
  esac
done
set +f
[ "$p_app" = 1 ] || { echo "DRUMSPIKE_INSTALLER_PARTS: app must be listed" >&2; exit 64; }
parts=app
[ "$p_vst3" = 0 ] || parts="$parts vst3"
[ "$p_au" = 0 ] || parts="$parts au"
[ "$p_aax" = 0 ] || parts="$parts aax"
case "$arch" in
  both) archs=$listed ;;
  arm64) archs=arm64 ;;
  x86_64)
    [ "$has_intel" = 1 ] || { echo "x86_64 is not a release architecture now (apps/desktop/scripts/release-archs); for a manual Intel run set DRUMSPIKE_RELEASE_ARCHS='arm64 x86_64'" >&2; exit 64; }
    archs=x86_64 ;;
  *) usage ;;
esac
[ "$draft" = 0 ] || [ "$publish" = 1 ] || { echo "--draft needs --publish or --publish-only" >&2; exit 64; }
[ "$replace" = 0 ] || [ "$publish" = 1 ] || { echo "--replace needs --publish or --publish-only" >&2; exit 64; }

root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
ident=${DRUMSPIKE_SIGN_IDENTITY:-}
profile=${DRUMSPIKE_NOTARY_PROFILE:-}
repo=${DRUMSPIKE_GH_REPO:-Cherry-Blossom-Valley/drumspike}
builder=apps/desktop/scripts/build-dmg.sh
version=$(sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' apps/desktop/src-tauri/tauri.conf.json | head -n 1)
tag="v$version"
log=${DRUMSPIKE_RELEASE_LOG:-$root/target/release-notary.log}
out="$root/target/release-$version"
# #1021: the installer, the one release file
inst=${DRUMSPIKE_INSTALLER_IDENTITY:-}
pkg_dir=${DRUMSPIKE_INSTALLER_DIR:-$root/target/installer}
pkg_asset="Drum-Spike_${version}.pkg"
pkg="$pkg_dir/$pkg_asset"
pkg_tool=tools/release/build_plugin_pkg.sh
pkg_check=tools/release/check_plugin_pkg.sh
delivery="${DS_ARA_DEPS:-$root/plugins/ara/.deps}/delivery"

has_part() { case " $parts " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }
bundle_name() {
  case "$1" in
    app) echo "Drum Spike.app" ;;
    vst3) echo DrumSpikeAra.vst3 ;;
    au) echo DrumSpikeAra.component ;;
    aax) echo DrumSpikeAra.aaxplugin ;;
  esac
}
choice_title() {
  case "$1" in
    app) echo "Drum Spike app" ;;
    vst3) echo "Plugin for VST3 hosts" ;;
    au) echo "Plugin for Logic (AU)" ;;
    aax) echo "Plugin for Pro Tools (AAX)" ;;
  esac
}
# part_fail <parts> <why>: stop, and name the value for a run without these parts
part_fail() {
  _rest=""
  for _p in $parts; do
    case " $1 " in *" $_p "*) ;; *) _rest="$_rest $_p" ;; esac
  done
  echo "release.sh: installer part '$1' failed: $2" >&2
  echo "release.sh: no installer was made. For an installer without it, rerun with DRUMSPIKE_INSTALLER_PARTS='${_rest# }'" >&2
  exit 1
}
# check_bundle <part> <bundle>: it is there and has the release version
check_bundle() {
  [ -d "$2" ] || part_fail "$1" "no bundle at $2"
  for _key in CFBundleShortVersionString CFBundleVersion; do
    _v=$(/usr/libexec/PlistBuddy -c "Print :$_key" "$2/Contents/Info.plist" 2>/dev/null) || _v=""
    [ "$_v" = "$version" ] || part_fail "$1" "$2: $_key is '$_v', the release is $version"
  done
}

# The triple of an architecture (the names of build-dmg.sh).
triple() { if [ "$1" = x86_64 ]; then echo x86_64-apple-darwin; else echo aarch64-apple-darwin; fi; }
bundle_of() {
  if [ -n "${DRUMSPIKE_BUNDLE_DIR:-}" ]; then echo "$DRUMSPIKE_BUNDLE_DIR"; else echo "$root/target/$(triple "$1")/release/bundle"; fi
}
app_of() { echo "$(bundle_of "$1")/macos/Drum Spike.app"; }

# The zip of the .app that goes to Apple (notarytool takes a zip, a .dmg or a .pkg, not a folder).
zip_of() { echo "$(bundle_of "$1")/notary/Drum Spike.app.zip"; }
# The notary log of one file: <log without .log>-<arch>-app.log
log_of() { echo "${log%.log}-$1-$2.log"; }

# Run a command, or only print it with --dry-run.
step() {
  if [ "$dry" = 1 ]; then
    printf 'DRY-RUN would run:'
    for _arg in "$@"; do printf " '%s'" "$_arg"; done
    printf '\n'
  else
    "$@"
  fi
}

if [ -z "$ident" ] || [ -z "$profile" ]; then
  if [ "$publish" = 1 ]; then
    echo "--publish needs a notarized installer: set DRUMSPIKE_SIGN_IDENTITY and DRUMSPIKE_NOTARY_PROFILE (docs/RELEASING.md)" >&2
    exit 1
  fi
  for a in $archs; do
    echo "== no signing: build the ad hoc .dmg ($a)"
    step env -u APPLE_SIGNING_IDENTITY -u APPLE_CERTIFICATE -u APPLE_CERTIFICATE_PASSWORD \
      -u APPLE_ID -u APPLE_PASSWORD -u APPLE_TEAM_ID -u APPLE_API_KEY -u APPLE_API_ISSUER -u APPLE_API_KEY_PATH \
      "$builder" --arch "$a"
  done
  echo "unsigned: B1/B2 missing"
  echo "Set DRUMSPIKE_SIGN_IDENTITY and DRUMSPIKE_NOTARY_PROFILE for a notarized release (docs/RELEASING.md)."
  exit 0
fi

# #1021: one installer with one app, and it is the Apple silicon one
if { [ "$publish" = 1 ] && [ "$has_intel" = 1 ]; } || [ "$archs" = "arm64 x86_64" ]; then
  echo "release.sh: there is no Intel installer (#1021): the installer holds the Apple silicon app. Set apps/desktop/scripts/release-archs to arm64." >&2
  exit 64
fi
if [ -z "$inst" ]; then
  echo "release.sh: DRUMSPIKE_INSTALLER_IDENTITY is not set: the installer needs the name of a \"Developer ID Installer\" certificate (docs/RELEASING.md)" >&2
  exit 1
fi

echo "== identity: $ident"
echo "== installer identity: $inst"
echo "== installer parts: $parts"
echo "== notary profile: $profile"
echo "== architectures: $archs"
if [ "$publish" = 1 ]; then
  echo "== publish: $tag to github.com/$repo$([ "$build" = 0 ] && echo ' (the existing installer)')"
fi

echo "== checks (read-only)"
if [ "$dry" = 1 ]; then
  echo "DRY-RUN would run: security find-identity -v -p codesigning   (look for the identity name)"
  echo "DRY-RUN would run: xcrun notarytool history --keychain-profile $profile   (the tool reads its own profile; nothing is printed)"
  echo "DRY-RUN no keychain command was run"
else
  command -v xcrun >/dev/null || { echo "xcrun not found: install the Xcode command line tools" >&2; exit 1; }
  if ! security find-identity -v -p codesigning | grep -F -q "\"$ident\""; then
    echo "identity not found in the keychain (or not valid): $ident" >&2
    echo "Check with: security find-identity -v -p codesigning" >&2
    exit 1
  fi
  # Ask notarytool itself: it finds its own keychain item (the item name is Apple's detail and
  # differs between versions) and signs in to Apple. Its output is not shown; the secret is never read.
  if ! xcrun notarytool history --keychain-profile "$profile" >/dev/null 2>&1; then
    echo "notary profile not usable: $profile (not in the keychain, or Apple refused it)" >&2
    echo "Check with: xcrun notarytool history --keychain-profile $profile" >&2
    echo "Make it once with: xcrun notarytool store-credentials $profile" >&2
    exit 1
  fi
  echo "identity and profile exist"
fi
if [ "$publish" = 1 ]; then
  if [ "$dry" = 1 ]; then
    echo "DRY-RUN would run: gh auth status   (the owner's gh login)"
    echo "DRY-RUN would run: git fetch origin; git branch -r --contains HEAD   (stop when HEAD is not pushed)"
    echo "DRY-RUN would run: gh release view $tag --repo $repo   (stop when it exists, unless --replace)"
    echo "DRY-RUN would run: git ls-remote --tags origin refs/tags/$tag   (stop when it exists, unless --replace)"
    if [ -n "$(git status --porcelain)" ]; then
      echo "DRY-RUN note: the work tree is not clean; a real --publish stops here"
    fi
  else
    command -v gh >/dev/null || { echo "gh not found: install the GitHub CLI and run gh auth login" >&2; exit 1; }
    gh auth status >/dev/null 2>&1 || { echo "gh is not logged in: run gh auth login" >&2; exit 1; }
    [ -z "$(git status --porcelain)" ] || { echo "the work tree is not clean: commit or stash first" >&2; exit 1; }
    git fetch -q origin
    [ -n "$(git branch -r --contains HEAD)" ] || { echo "HEAD $(git rev-parse --short HEAD) is not pushed: push it first" >&2; exit 1; }
    if gh release view "$tag" --repo "$repo" >/dev/null 2>&1; then exists=1; fi
    if git ls-remote --exit-code --tags origin "refs/tags/$tag" >/dev/null 2>&1; then
      # --draft: the tag of the workflow run points at HEAD (annotated tags: the peeled line ^{})
      tagsha=$(git ls-remote --tags origin "refs/tags/$tag" "refs/tags/$tag^{}" | awk '{print $1}' | tail -n 1)
      if [ "$draft" = 1 ] && [ "$tagsha" = "$(git rev-parse HEAD)" ]; then
        echo "tag $tag exists on origin at HEAD: fine for a draft"
      else
        exists=1
      fi
    fi
    if [ "$exists" = 1 ] && [ "$replace" = 0 ]; then
      echo "release or tag $tag exists on github.com/$repo: stop (use --replace to delete and publish again)" >&2
      exit 1
    fi
  fi
fi

# Send one file to Apple and wait; stop with Apple's reason when it is not accepted.
notarize() {
  _file=$1
  _log=$2
  if [ "$dry" = 1 ]; then
    step xcrun notarytool submit "$_file" --keychain-profile "$profile" --wait
    return 0
  fi
  mkdir -p "$(dirname "$_log")"
  xcrun notarytool submit "$_file" --keychain-profile "$profile" --wait 2>&1 | tee "$_log"
  if ! grep -q 'status: Accepted' "$_log"; then
    id=$(sed -n 's/^ *id: *\([0-9a-f-]*\).*/\1/p' "$_log" | head -n 1)
    echo "notarization was not accepted ($_file). Apple's reason:" >&2
    if [ -n "$id" ]; then xcrun notarytool log "$id" --keychain-profile "$profile" >&2 || true; fi
    echo "See docs/RELEASING.md, section 'Errors'." >&2
    exit 1
  fi
}

if [ "$build" = 1 ]; then
  # #1021: an installer of an earlier run must not stay when this run fails
  step rm -f "$pkg"
  for a in $archs; do
    app=$(app_of "$a")
    zip=$(zip_of "$a")
    echo "== $a: build and sign the .app (hardened runtime, entitlements, secure timestamp)"
    # The Tauri build must not sign or notarize by itself: remove its signing variables.
    step env -u APPLE_SIGNING_IDENTITY -u APPLE_CERTIFICATE -u APPLE_CERTIFICATE_PASSWORD \
      -u APPLE_ID -u APPLE_PASSWORD -u APPLE_TEAM_ID -u APPLE_API_KEY -u APPLE_API_ISSUER -u APPLE_API_KEY_PATH \
      DS_CODESIGN_IDENTITY="$ident" DS_CODESIGN_TIMESTAMP=1 "$builder" --arch "$a" --app-only

    echo "== $a: check the signature of the .app"
    step codesign --verify --deep --strict --verbose=2 "$app"
    if [ "$dry" = 1 ]; then
      echo "DRY-RUN would check: Authority=Developer ID Application, TeamIdentifier=2NZX5Q2ESG, flags with 'runtime', a Timestamp line"
    else
      code="$app"
      info=$(codesign -dvv "$code" 2>&1)
        echo "$info" | grep -E 'Identifier|flags|Authority|TeamIdentifier|Timestamp' || true
        echo "$info" | grep -q 'Authority=Developer ID Application' || { echo "$code is not signed with a Developer ID" >&2; exit 1; }
        echo "$info" | grep -q 'flags=.*runtime' || { echo "hardened runtime flag missing: $code" >&2; exit 1; }
        echo "$info" | grep -q '^Timestamp=' || { echo "secure timestamp missing: $code" >&2; exit 1; }
    fi

    echo "== $a: notarize the .app (a zip of it; waits for Apple; log: $(log_of "$a" app))"
    if [ "$dry" = 0 ]; then mkdir -p "$(dirname "$zip")"; rm -f "$zip"; fi
    step ditto -c -k --keepParent "$app" "$zip"
    notarize "$zip" "$(log_of "$a" app)"
    echo "== $a: staple the .app and validate"
    step xcrun stapler staple "$app"
    step xcrun stapler validate "$app"
    step rm -f "$zip"
    if [ "$dry" = 0 ]; then echo "signed and notarized: $app"; fi
  done
fi

# #1021: the installer, after the app is built, notarized and checked
if [ "$build" = 1 ] && [ "$archs" = x86_64 ]; then
  echo "== installer: none for x86_64 (#1021); only the Intel .app was built"
elif [ "$build" = 1 ]; then
  echo "== installer: $pkg_asset (parts: $parts)"
  plugins=""
  ! has_part vst3 || plugins=vst3
  ! has_part au || plugins="$plugins au"
  plugins=${plugins# }
  if [ -n "$plugins" ]; then
    echo "== build the plugin bundles ($plugins)"
    step plugins/ara/check.sh build || part_fail "$plugins" "plugins/ara/check.sh build failed (did plugins/ara/check.sh deps run on this machine?)"
    if [ "$dry" = 0 ]; then
      for p in $plugins; do check_bundle "$p" "$delivery/$(bundle_name "$p")"; done
    fi
  fi
  aax=""
  if has_part aax; then
    if [ -n "${DRUMSPIKE_AAX_BUNDLE:-}" ]; then
      aax=$DRUMSPIKE_AAX_BUNDLE
      check_bundle aax "$aax"
    elif [ -n "${DRUMSPIKE_AAX_COMMAND:-}" ]; then
      if [ "$dry" = 1 ]; then
        step "$DRUMSPIKE_AAX_COMMAND"
        aax="<the bundle that DRUMSPIKE_AAX_COMMAND prints>"
      else
        said=$("$DRUMSPIKE_AAX_COMMAND") || part_fail aax "DRUMSPIKE_AAX_COMMAND failed"
        aax=$(printf '%s\n' "$said" | tail -n 1)
        check_bundle aax "$aax"
      fi
    else
      part_fail aax "set DRUMSPIKE_AAX_BUNDLE or DRUMSPIKE_AAX_COMMAND"
    fi
    step codesign --verify --deep --strict --verbose=2 "$aax" || part_fail aax "codesign --verify failed on $aax"
  fi
  set -- --arch arm64 --app "$(app_of arm64)" --out "$pkg_dir"
  if has_part vst3; then set -- "$@" --bundle "$delivery/DrumSpikeAra.vst3"; else set -- "$@" --no-vst3; fi
  if has_part au; then set -- "$@" --au "$delivery/DrumSpikeAra.component"; else set -- "$@" --no-au; fi
  [ -z "$aax" ] || set -- "$@" --aax "$aax"
  [ "$dry" = 0 ] || set -- --dry-run "$@"
  if ! "$pkg_tool" "$@"; then
    rm -f "$pkg"
    if [ "$parts" = app ]; then
      echo "release.sh: the installer failed (see the output above)" >&2
    else
      echo "release.sh: the installer failed (see the output above). For an app-only installer, rerun with DRUMSPIKE_INSTALLER_PARTS='app'" >&2
    fi
    exit 1
  fi
fi

if [ "$publish" = 0 ]; then
  if [ "$dry" = 1 ]; then
    echo "DRY-RUN done. Nothing was built, signed or sent."
  elif [ "$archs" = x86_64 ]; then
    echo "Next: check the Intel app on the Intel Mac (docs/RELEASING.md)."
  else
    echo "Next: check on a second Mac (docs/RELEASING.md), then --publish-only."
  fi
  exit 0
fi

echo "== publish $tag: assets"
if [ "$build" = 0 ]; then
  if [ "$dry" = 0 ] && [ ! -f "$pkg" ]; then
    echo "no installer: $pkg (run release.sh without --publish-only first)" >&2
    exit 1
  fi
  step xcrun stapler validate "$pkg"
  step spctl -a -t install -vv "$pkg"
fi
# #1021: the installer passes the strict check and holds exactly the named parts, else no release
if [ "$dry" = 1 ]; then
  step "$pkg_check" --arch arm64 --version "$version" "$pkg"
else
  if ! report=$("$pkg_check" --arch arm64 --version "$version" "$pkg"); then
    printf '%s\n' "$report"
    echo "release.sh: the installer fails its check: no release" >&2
    exit 1
  fi
  printf '%s\n' "$report"
  held=""
  for p in app vst3 au aax; do
    if printf '%s\n' "$report" | grep -F -q "ok:   $(bundle_name "$p"): install location"; then held="$held $p"; fi
  done
  if [ "${held# }" != "$parts" ]; then
    echo "release.sh: the installer holds '${held# }', DRUMSPIKE_INSTALLER_PARTS names '$parts': build it again, or name what it holds" >&2
    exit 1
  fi
fi
if [ -f "$pkg" ]; then h=$(shasum -a 256 "$pkg" | cut -d' ' -f1); else h="(made by the build above)"; fi
sums="$h  $pkg_asset
"

notes_text() {
  echo "Drum Spike $version for macOS."
  echo
  echo "Drum Spike finds the hits in your close-mic drum tracks and writes MIDI and spike files for them."
  echo
  echo "## Downloads"
  echo
  echo "- \`$pkg_asset\`: the installer for Apple silicon Macs (M1 and newer). It installs these parts (Customize selects them):"
  for p in $parts; do echo "  - $(choice_title "$p")"; done
  echo
  if [ "$parts" != app ]; then echo "The app works without the plugins."; echo; fi
  echo "The files are signed with a Developer ID and notarized by Apple. Check a download with \`shasum -a 256 -c SHA256SUMS\`."
  echo
  echo "## What changed"
  echo
  if [ -n "${DRUMSPIKE_RELEASE_NOTES:-}" ]; then
    cat "$DRUMSPIKE_RELEASE_NOTES"
  else
    prev=$(git describe --tags --abbrev=0 HEAD 2>/dev/null || true)
    if [ -z "$prev" ]; then
      echo "First release of the desktop app: projects, track import, DSP drum detection, the editor, playback, MIDI and spike export."
    else
      echo "Changes since $prev:"
      echo
      git log --format='- %s' "$prev..HEAD" | head -n 30
    fi
  fi
  echo
  echo "Drum Spike is free and open source (Apache-2.0)."
}

if [ "$dry" = 1 ]; then
  echo "DRY-RUN tag: $tag (repository $repo, commit $(git rev-parse --short HEAD))"
  echo "DRY-RUN assets and SHA-256 (file SHA256SUMS):"
  printf '%s' "$sums" | sed 's/^/  /'
  echo "  SHA256SUMS"
  echo "DRY-RUN notes:"
  notes_text | sed 's/^/  | /'
else
  rm -rf "$out"
  mkdir -p "$out"
  cp "$pkg" "$out/$pkg_asset"
  (cd "$out" && shasum -a 256 "$pkg_asset" > SHA256SUMS)
  notes_text > "$out/notes.md"
  echo "assets in $out:"
  cat "$out/SHA256SUMS"
fi

if [ "$replace" = 1 ]; then
  if [ "$dry" = 1 ]; then
    echo "DRY-RUN would run (only when the release or tag exists): gh release delete $tag --repo $repo --yes --cleanup-tag"
  elif [ "$exists" = 1 ]; then
    gh release delete "$tag" --repo "$repo" --yes --cleanup-tag
    git push -q origin ":refs/tags/$tag" 2>/dev/null || true
  fi
fi
draftflag=""
[ "$draft" = 0 ] || draftflag="--draft"
# shellcheck disable=SC2086
step gh release create "$tag" "$out/$pkg_asset" "$out/SHA256SUMS" --repo "$repo" --target "$(git rev-parse HEAD)" \
  --title "Drum Spike $version" --notes-file "$out/notes.md" $draftflag
# #511 #1021: the installer as downloaded from the draft: checksum, signature, staple, version
draft_check_pkg() {
  _id=$(gh api "repos/$repo/releases" --paginate --jq ".[] | select(.tag_name==\"$tag\") | .assets[] | select(.name==\"$pkg_asset\") | .id" | head -n 1)
  _sid=$(gh api "repos/$repo/releases" --paginate --jq ".[] | select(.tag_name==\"$tag\") | .assets[] | select(.name==\"SHA256SUMS\") | .id" | head -n 1)
  [ -n "$_id" ] && [ -n "$_sid" ] || { echo "the draft has no $pkg_asset or SHA256SUMS asset" >&2; return 1; }
  _d=$(mktemp -d)
  gh api "repos/$repo/releases/assets/$_id" -H "Accept: application/octet-stream" > "$_d/$pkg_asset" || return 1
  gh api "repos/$repo/releases/assets/$_sid" -H "Accept: application/octet-stream" > "$_d/SHA256SUMS" || return 1
  "$pkg_check" --arch arm64 --version "$version" --sums "$_d/SHA256SUMS" "$_d/$pkg_asset"
  _rc=$?
  rm -rf "$_d"
  return $_rc
}
if [ "$dry" = 1 ]; then
  echo "DRY-RUN would check the draft: download $pkg_asset and SHA256SUMS of the draft; $pkg_check --arch arm64 --version $version --sums SHA256SUMS $pkg_asset"
elif [ "$draft" = 1 ]; then
  echo "== check the installer as downloaded from the draft"
  if ! draft_check_pkg; then
    echo "release.sh: the installer of the draft FAILS its check. Do not publish it. Delete the draft: gh release delete $tag --repo $repo --yes" >&2
    exit 1
  fi
else
  echo "installer: not downloaded for a check (only a draft is checked after the upload)"
fi
if [ "$dry" = 1 ]; then
  echo "DRY-RUN done. Nothing was built, signed, sent or published."
else
  gh release view "$tag" --repo "$repo" --json url,tagName,assets --jq '.url, (.assets[] | .name)'
  if [ "$draft" = 1 ]; then
    echo "draft release created: $(gh release view "$tag" --repo "$repo" --json url --jq .url), publish it in GitHub"
  else
    echo "published: $tag (the repository is private: only collaborators see the page)"
  fi
fi
