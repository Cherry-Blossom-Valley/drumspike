#!/bin/sh
# #511 #993: check the installer package of Drum Spike (the DAW plugin and, optionally, the app). It never
# installs: the package is expanded into a temp folder (pkgutil --expand-full) and read there.
#   tools/release/check_plugin_pkg.sh [--unsigned-ok] [--arch arm64] [--version X.Y.Z] [--sums SHA256SUMS] <file.pkg>
# The package holds one component for each bundle, at least one of: Drum Spike.app,
# DrumSpikeAra.aaxplugin, DrumSpikeAra.vst3, DrumSpikeAra.component (AU). Every component that is present
# is checked. Checks (every line prints what it found; an empty match is a FAIL, never a pass):
#   1 payload   the product definition has a title, one choice for each component, the wanted
#               hostArchitectures and no script; per component: its install location, a payload of
#               its bundle and nothing else, no install script, not relocatable, no symlink that
#               leaves the bundle
#   2 signature pkgutil --check-signature names a Developer ID Installer certificate, spctl -a -t install
#               accepts, stapler validate passes; the VST3 and the AU (and the CLAP inside) have a
#               Developer ID Application signature with the hardened runtime and a secure timestamp;
#               the app has one with the hardened runtime, and stapler validate passes on it.
#               The AAX bundle is signed elsewhere: line 3 verifies it and prints what it found
#   3 bundle    codesign --verify --deep --strict passes on each bundle; lipo names arm64 and x86_64 for
#               every binary (with --arch arm64 or DRUMSPIKE_PLUGIN_ARCHS=arm64: at least arm64)
#   4 version   the version of each component package, bundle and CLAP equals the app version (default:
#               apps/desktop/src-tauri/tauri.conf.json; --version X.Y.Z names it, for a package
#               checked away from the repository), and plugins/ara/Cargo.toml says the same
#   5 sums      only with --sums: the sha256 of the package equals its line in SHA256SUMS
# --unsigned-ok (dev machines): skips ONLY line 2 and says so. The default is strict.
# Exit 0 = every check passed, 1 = a FAIL, 64 = usage.
set -u

usage() {
  echo "usage: check_plugin_pkg.sh [--unsigned-ok] [--arch arm64] [--version X.Y.Z] [--sums SHA256SUMS] <file.pkg>" >&2
  exit 64
}

unsigned_ok=0
want=""
sums=""
pkg=""
archs=${DRUMSPIKE_PLUGIN_ARCHS:-arm64 x86_64}
while [ $# -gt 0 ]; do
  case "$1" in
    --unsigned-ok) unsigned_ok=1 ;;
    --version) [ $# -ge 2 ] || usage; want=$2; shift ;;
    --sums) [ $# -ge 2 ] || usage; sums=$2; shift ;;
    --arch) [ $# -ge 2 ] || usage; archs=$2; shift ;;
    -*) usage ;;
    *) [ -z "$pkg" ] || usage; pkg=$1 ;;
  esac
  shift
done
[ -n "$pkg" ] || usage
case "$archs" in
  arm64) hostarchs=arm64 ;;
  "arm64 x86_64"|universal) archs="arm64 x86_64"; hostarchs=arm64,x86_64 ;;
  *) echo "unknown plugin architectures '$archs' (arm64, or the default 'arm64 x86_64')" >&2; exit 64 ;;
esac
[ -f "$pkg" ] || { echo "FAIL: no such file: $pkg" >&2; exit 1; }

root=$(cd "$(dirname "$0")/../.." && pwd)
pb=/usr/libexec/PlistBuddy
fails=0

ok() { echo "ok:   $*"; }
fail() { echo "FAIL: $*"; fails=$((fails + 1)); }
# need_value <what> <value>: an empty value is a FAIL (a check that found nothing proved nothing)
need_value() { [ -n "$2" ] || { fail "$1: found nothing"; return 1; }; }

tmp=$(mktemp -d "${TMPDIR:-/tmp}/check-plugin-pkg.XXXXXX") || exit 1
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "== package: $pkg"
if ! pkgutil --expand-full "$pkg" "$tmp/x" >"$tmp/expand.log" 2>&1; then
  sed -e 's/^/pkgutil: /' "$tmp/expand.log" | head -n 5
  fail "1 payload: pkgutil cannot expand the package"
  echo "FAIL: $fails check(s) failed"
  exit 1
fi

# kind_of <kind>: the bundle name and the install location
kind_of() {
  case "$1" in
    vst3) name=DrumSpikeAra.vst3; location=/Library/Audio/Plug-Ins/VST3 ;;
    au) name=DrumSpikeAra.component; location=/Library/Audio/Plug-Ins/Components ;;
    aax) name=DrumSpikeAra.aaxplugin; location="/Library/Application Support/Avid/Audio/Plug-Ins" ;;
    app) name="Drum Spike.app"; location=/Applications ;;
  esac
}
# of <kind>: sets name, location, comp (the expanded component), info, payload, b (the bundle), clap
of() {
  kind_of "$1"
  eval "comp=\$comp_$1"
  info="$comp/PackageInfo"
  payload="$comp/Payload"
  b="$payload/$name"
  clap="$b/Contents/PlugIns/DrumSpikeAra.clap"
}

# ---- 1 payload
echo "== 1 payload"
find "$tmp/x" -maxdepth 2 -name PackageInfo | sort >"$tmp/comps"
ncomp=$(grep -c . "$tmp/comps")
if [ "$ncomp" -gt 0 ]; then ok "$ncomp component package(s)"; else fail "1 payload: no component package"; fi
kinds=""
comp_vst3=""
comp_au=""
comp_aax=""
comp_app=""
while IFS= read -r pi; do
  dir=$(dirname "$pi")
  found=""
  for k in vst3 au aax app; do
    kind_of "$k"
    if [ -e "$dir/Payload/$name" ]; then found=$k; break; fi
  done
  if [ -z "$found" ]; then
    fail "1 payload: component $(basename "$dir") holds none of the four bundles (top: $(ls "$dir/Payload" 2>/dev/null | tr '\n' ' '))"
    continue
  fi
  eval "have=\$comp_$found"
  if [ -n "$have" ]; then fail "1 payload: two components hold $name"; continue; fi
  eval "comp_$found=\$dir"
  kinds="$kinds $found"
done <"$tmp/comps"
[ -n "$kinds" ] || fail "1 payload: no component holds the app or a plugin bundle"

dist="$tmp/x/Distribution"
if [ -f "$dist" ]; then
  title=$(sed -n 's/.*<title>\([^<]*\)<\/title>.*/\1/p' "$dist" | head -n 1)
  if need_value "1 payload: the title of the product definition" "$title"; then ok "title '$title'"; fi
  ha=$(sed -n 's/.*hostArchitectures="\([^"]*\)".*/\1/p' "$dist" | head -n 1)
  if need_value "1 payload: hostArchitectures" "$ha"; then
    got=$(echo "$ha" | tr ',' '\n' | sort | tr '\n' ' ')
    exp=$(echo "$hostarchs" | tr ',' '\n' | sort | tr '\n' ' ')
    if [ "$got" = "$exp" ]; then ok "hostArchitectures $ha"; else fail "1 payload: hostArchitectures is '$ha' (want $hostarchs)"; fi
  fi
  nchoice=$(grep -c '<choice ' "$dist")
  if [ "$nchoice" = "$ncomp" ]; then ok "$nchoice choice(s) for $ncomp component(s)"; else fail "1 payload: $nchoice choice(s) for $ncomp component(s)"; fi
  if grep -q '<script' "$dist"; then fail "1 payload: the product definition carries a script"; else ok "no script in the product definition"; fi
else
  fail "1 payload: no product definition (Distribution) in the package"
fi

for k in $kinds; do
  of "$k"
  loc=$(sed -n 's/.*install-location="\([^"]*\)".*/\1/p' "$info" | head -n 1)
  if need_value "1 payload: install-location of $name" "$loc"; then
    if [ "$loc" = "$location" ]; then ok "$name: install location $loc"; else fail "1 payload: install location is '$loc' (want $location)"; fi
  fi
  entries=$(find "$payload" -mindepth 1 -maxdepth 1 | sed "s#^$payload/##" | sort)
  if need_value "1 payload: top-level entries of $name" "$entries"; then
    if [ "$entries" = "$name" ]; then ok "the payload holds $name and nothing else at the top"; else fail "1 payload: top-level entries are: $(echo "$entries" | tr '\n' ' ') (want only $name)"; fi
  fi
  nfiles=$(find "$payload" -type f | wc -l | tr -d ' ')
  if [ "${nfiles:-0}" -gt 0 ]; then ok "$name: $nfiles files below the bundle"; else fail "1 payload: no file in the payload of $name"; fi
  if [ -e "$comp/Scripts" ]; then fail "1 payload: the package carries install scripts ($(ls "$comp/Scripts" | tr '\n' ' '))"; else ok "$name: no install script"; fi
  # a symlink that leaves the bundle would write or read elsewhere; a dangling one counts as leaving
  broot=$(cd "$b" 2>/dev/null && pwd -P)
  find "$b" -type l >"$tmp/links" 2>/dev/null
  outside=""
  while IFS= read -r l; do
    t=$(readlink "$l")
    real=$(realpath "$l" 2>/dev/null)
    case "$t" in /*) real="" ;; esac
    case "$real" in "$broot"|"$broot"/*) ;; *) outside="$outside ${l#"$payload"/} -> $t;" ;; esac
  done <"$tmp/links"
  if [ -n "$outside" ]; then fail "1 payload: symlink out of the bundle:$outside"; else ok "$name: no symlink leaves the bundle ($(grep -c . "$tmp/links") symlinks)"; fi
  # an empty <relocate/> is the normal case; a <relocate> with bundles inside lets the installer move to a copy elsewhere
  if grep -q '<relocate>' "$info" 2>/dev/null; then fail "1 payload: the bundle is relocatable (the installer could update a copy elsewhere): $name"; else ok "$name: the bundle is not relocatable"; fi
  [ -d "$b" ] || fail "1 payload: no $name directory in the payload"
  if [ "$k" = vst3 ] || [ "$k" = au ]; then [ -d "$clap" ] || fail "1 payload: no CLAP inside $name ($clap)"; fi
done

# ---- 2 signature
echo "== 2 signature"
if [ "$unsigned_ok" = 1 ]; then
  echo "SKIPPED (--unsigned-ok): the package signature, spctl, stapler and the Developer ID signature of the bundles were NOT checked."
  echo "SKIPPED (--unsigned-ok): do not ship this package."
else
  sig=$(pkgutil --check-signature "$pkg" 2>&1)
  if need_value "2 signature: pkgutil --check-signature" "$sig"; then
    if printf '%s\n' "$sig" | grep -q 'Developer ID Installer'; then
      ok "pkgutil: $(printf '%s\n' "$sig" | grep -m1 'Developer ID Installer' | sed 's/^ *[0-9]*\. *//')"
    else
      fail "2 signature: pkgutil --check-signature names no Developer ID Installer certificate ($(printf '%s\n' "$sig" | grep -m1 -i 'status' | sed 's/^ *//'))"
    fi
  fi
  sp=$(spctl -a -t install -vv "$pkg" 2>&1); sprc=$?
  if [ $sprc = 0 ] && need_value "2 signature: spctl" "$sp"; then ok "spctl accepts: $(printf '%s\n' "$sp" | tr '\n' ' ')"; else fail "2 signature: spctl -a -t install refused (rc=$sprc): $(printf '%s\n' "$sp" | tr '\n' ' ')"; fi
  st=$(xcrun stapler validate "$pkg" 2>&1); strc=$?
  if [ $strc = 0 ]; then ok "stapler: $(printf '%s\n' "$st" | tail -n 1)"; else fail "2 signature: stapler validate failed (rc=$strc): $(printf '%s\n' "$st" | tail -n 1)"; fi
  for k in $kinds; do
    [ "$k" != aax ] || continue
    of "$k"
    if [ "$k" = app ]; then
      ci=$(codesign -dvv "$b" 2>&1)
      if need_value "2 signature: codesign -dvv $name" "$ci"; then
        printf '%s\n' "$ci" | grep -q 'Authority=Developer ID Application' && ok "$name: Developer ID Application" || fail "2 signature: $name is not signed with a Developer ID Application certificate"
        printf '%s\n' "$ci" | grep -q 'flags=.*runtime' && ok "$name: hardened runtime" || fail "2 signature: $name has no hardened runtime flag"
      fi
      st=$(xcrun stapler validate "$b" 2>&1); strc=$?
      if [ $strc = 0 ] && need_value "2 signature: stapler on $name" "$st"; then ok "stapler on $name: $(printf '%s\n' "$st" | tail -n 1)"; else fail "2 signature: stapler validate failed (rc=$strc) on $name: $(printf '%s\n' "$st" | tail -n 1)"; fi
      continue
    fi
    for code in "$b" "$clap"; do
      ci=$(codesign -dvv "$code" 2>&1)
      what="$name $(basename "$code")"
      [ "$code" = "$b" ] && what=$name
      if need_value "2 signature: codesign -dvv $what" "$ci"; then
        printf '%s\n' "$ci" | grep -q 'Authority=Developer ID Application' && ok "$what: Developer ID Application" || fail "2 signature: $what is not signed with a Developer ID Application certificate"
        printf '%s\n' "$ci" | grep -q 'flags=.*runtime' && ok "$what: hardened runtime" || fail "2 signature: $what has no hardened runtime flag"
        printf '%s\n' "$ci" | grep -q '^Timestamp=' && ok "$what: secure timestamp" || fail "2 signature: $what has no secure timestamp"
      fi
    done
  done
fi

# ---- 3 bundle
echo "== 3 bundle"
for k in $kinds; do
  of "$k"
  [ -d "$b" ] || continue
  cs=$(codesign --verify --deep --strict --verbose=2 "$b" 2>&1); csrc=$?
  if [ $csrc = 0 ]; then ok "codesign --verify --deep --strict passes on $name"; else fail "3 bundle: codesign --verify failed (rc=$csrc) on $name: $(printf '%s\n' "$cs" | head -n 2 | tr '\n' ' ')"; fi
  if [ "$k" = aax ]; then
    found=$(codesign -dvv "$b" 2>&1 | grep -E 'flags=|^Authority=|^Signature=|^Timestamp=|^TeamIdentifier=')
    if need_value "3 bundle: codesign -dvv $name" "$found"; then
      echo "found: $name signature (not demanded): $(printf '%s' "$found" | sed 's/.*\(flags=[^ ]*\).*/\1/' | tr '\n' ' ')"
    fi
  fi
  find "$b" -type f -path '*/Contents/MacOS/*' | sort >"$tmp/bins"
  nbin=0
  while IFS= read -r f; do
    nbin=$((nbin + 1))
    got=$(lipo -archs "$f" 2>&1)
    short=${f#"$payload"/}
    good=0
    if [ "$archs" = arm64 ]; then
      printf ' %s ' "$got" | grep -q ' arm64 ' && good=1
    else
      printf ' %s ' "$got" | grep -q ' arm64 ' && printf ' %s ' "$got" | grep -q ' x86_64 ' && good=1
    fi
    if [ "$good" = 1 ]; then ok "lipo: $short is $got"; else fail "3 bundle: lipo names '$got' for $short (want $([ "$archs" = arm64 ] && echo 'arm64' || echo 'arm64 and x86_64'))"; fi
  done <"$tmp/bins"
  [ "$nbin" -gt 0 ] && ok "$name: $nbin binaries checked" || fail "3 bundle: no binary found in $name"
done

# ---- 4 version
echo "== 4 version"
if [ -z "$want" ]; then
  conf="$root/apps/desktop/src-tauri/tauri.conf.json"
  want=$(sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' "$conf" 2>/dev/null | head -n 1)
  if need_value "4 version: the app version in tauri.conf.json" "$want"; then ok "app version $want (tauri.conf.json)"; fi
  crate=$(/usr/bin/awk -F'"' '/^\[package\]/{p=1;next} /^\[/{p=0} p && /^version *=/{print $2; exit}' "$root/plugins/ara/Cargo.toml" 2>/dev/null)
  if need_value "4 version: the plugin version in plugins/ara/Cargo.toml" "$crate"; then
    if [ "$crate" = "$want" ]; then ok "plugins/ara/Cargo.toml says $crate"; else fail "4 version: plugins/ara/Cargo.toml says $crate, the app $want"; fi
  fi
else
  ok "app version $want (--version)"
fi
if [ -n "$want" ]; then
  for k in $kinds; do
    of "$k"
    pkgver=$(sed -n 's/.*<pkg-info[^>]* version="\([^"]*\)".*/\1/p' "$info" | head -n 1)
    if need_value "4 version: PackageInfo version of $name" "$pkgver"; then
      if [ "$pkgver" = "$want" ]; then ok "package version $pkgver ($name)"; else fail "4 version: the package says $pkgver, the app $want ($name)"; fi
    fi
    set -- "$b"
    if [ "$k" = vst3 ] || [ "$k" = au ]; then set -- "$b" "$clap"; fi
    for p in "$@"; do
      what=$(basename "$p")
      [ "$p" = "$b" ] || what="$name $what"
      for key in CFBundleShortVersionString CFBundleVersion; do
        v=$("$pb" -c "Print :$key" "$p/Contents/Info.plist" 2>/dev/null)
        if need_value "4 version: $key of $what" "$v"; then
          if [ "$v" = "$want" ]; then ok "$what $key $v"; else fail "4 version: $what $key is $v, the app $want"; fi
        fi
      done
    done
  done
fi

# ---- 5 sums
if [ -n "$sums" ]; then
  echo "== 5 sums"
  name=$(basename "$pkg")
  line=$(awk -v n="$name" '{f=$2; sub(/^\*/,"",f); if (f==n) print $1}' "$sums" 2>/dev/null | head -n 1)
  if need_value "5 sums: the line of $name in $sums" "$line"; then
    got=$(shasum -a 256 "$pkg" | cut -d' ' -f1)
    if [ "$got" = "$line" ]; then ok "sha256 $got equals SHA256SUMS"; else fail "5 sums: sha256 is $got, SHA256SUMS says $line"; fi
  fi
fi

echo "== result"
if [ "$fails" = 0 ]; then
  if [ "$unsigned_ok" = 1 ]; then echo "PASS (unsigned-ok: the signature checks were skipped)"; else echo "PASS"; fi
  exit 0
fi
echo "FAIL: $fails check(s) failed"
exit 1
