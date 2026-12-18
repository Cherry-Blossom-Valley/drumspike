#!/bin/sh
# #511: check the installer package of the DAW plugin. It never installs: the package is expanded into
# a temp folder (pkgutil --expand-full) and read there.
#   tools/release/check_plugin_pkg.sh [--unsigned-ok] [--version X.Y.Z] [--sums SHA256SUMS] <file.pkg>
# Checks (every line prints what it found; an empty match is a FAIL, never a pass):
#   1 payload   one component, install location /Library/Audio/Plug-Ins/VST3, a payload of the
#               VST3 bundle and nothing else, no install script, the bundle not relocatable
#   2 signature pkgutil --check-signature names a Developer ID Installer certificate, spctl -a -t install
#               accepts, stapler validate passes, the bundle has a Developer ID Application
#               signature with the hardened runtime and a secure timestamp
#   3 bundle    codesign --verify --deep --strict passes on the bundle and the CLAP inside it;
#               lipo names arm64 and x86_64 for every binary
#   4 version   the version of the package, the VST3 and the CLAP equals the app version (default:
#               apps/desktop/src-tauri/tauri.conf.json; --version X.Y.Z names it, for a package
#               checked away from the repository), and plugins/ara/Cargo.toml says the same
#   5 sums      only with --sums: the sha256 of the package equals its line in SHA256SUMS
# --unsigned-ok (dev machines): skips ONLY line 2 and says so. The default is strict.
# Exit 0 = every check passed, 1 = a FAIL, 64 = usage.
set -u

usage() {
  echo "usage: check_plugin_pkg.sh [--unsigned-ok] [--version X.Y.Z] [--sums SHA256SUMS] <file.pkg>" >&2
  exit 64
}

unsigned_ok=0
want=""
sums=""
pkg=""
while [ $# -gt 0 ]; do
  case "$1" in
    --unsigned-ok) unsigned_ok=1 ;;
    --version) [ $# -ge 2 ] || usage; want=$2; shift ;;
    --sums) [ $# -ge 2 ] || usage; sums=$2; shift ;;
    -*) usage ;;
    *) [ -z "$pkg" ] || usage; pkg=$1 ;;
  esac
  shift
done
[ -n "$pkg" ] || usage
[ -f "$pkg" ] || { echo "FAIL: no such file: $pkg" >&2; exit 1; }

root=$(cd "$(dirname "$0")/../.." && pwd)
pb=/usr/libexec/PlistBuddy
location=/Library/Audio/Plug-Ins/VST3
bundle_name=DrumSpikeAra.vst3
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

# ---- 1 payload
echo "== 1 payload"
if [ -f "$tmp/x/PackageInfo" ]; then
  comps="$tmp/x"
else
  comps=$(find "$tmp/x" -mindepth 2 -maxdepth 2 -name PackageInfo -exec dirname {} \;)
fi
ncomp=$(printf '%s\n' "$comps" | grep -c .)
if [ "$ncomp" = 1 ]; then ok "one component package"; else fail "1 payload: $ncomp component packages (want exactly 1)"; fi
comp=$(printf '%s\n' "$comps" | head -n 1)
info="$comp/PackageInfo"
loc=""
pkgver=""
if [ -f "$info" ]; then
  loc=$(sed -n 's/.*install-location="\([^"]*\)".*/\1/p' "$info" | head -n 1)
  pkgver=$(sed -n 's/.*<pkg-info[^>]* version="\([^"]*\)".*/\1/p' "$info" | head -n 1)
fi
if need_value "1 payload: install-location" "$loc"; then
  if [ "$loc" = "$location" ]; then ok "install location $loc"; else fail "1 payload: install location is '$loc' (want $location)"; fi
fi
payload="$comp/Payload"
entries=""
if [ -d "$payload" ]; then entries=$(find "$payload" -mindepth 1 -maxdepth 1 | sed "s#^$payload/##" | sort); fi
if need_value "1 payload: top-level entries" "$entries"; then
  if [ "$entries" = "$bundle_name" ]; then ok "the payload holds $bundle_name and nothing else at the top"; else fail "1 payload: top-level entries are: $(echo "$entries" | tr '\n' ' ') (want only $bundle_name)"; fi
fi
nfiles=$(find "$payload" -type f 2>/dev/null | wc -l | tr -d ' ')
if [ "${nfiles:-0}" -gt 0 ]; then ok "$nfiles files below the bundle"; else fail "1 payload: no file in the payload"; fi
if [ -e "$comp/Scripts" ]; then fail "1 payload: the package carries install scripts ($(ls "$comp/Scripts" | tr '\n' ' '))"; else ok "no install script"; fi
# a symlink that leaves the bundle would write elsewhere on a later copy
outside=$(find "$payload" -type l -exec sh -c 'for l; do t=$(readlink "$l"); case "$t" in /*|../*) echo "$l -> $t";; esac; done' _ {} + 2>/dev/null)
if [ -n "$outside" ]; then fail "1 payload: symlink out of the bundle: $outside"; else ok "no symlink leaves the bundle"; fi
# an empty <relocate/> is the normal case; a <relocate> with bundles inside lets the installer move to a copy elsewhere
if grep -q '<relocate>' "$info" 2>/dev/null; then fail "1 payload: the bundle is relocatable (the installer could update a copy elsewhere)"; else ok "the bundle is not relocatable"; fi
b="$payload/$bundle_name"
clap="$b/Contents/PlugIns/DrumSpikeAra.clap"
[ -d "$b" ] || fail "1 payload: no $bundle_name directory in the payload"
[ -d "$clap" ] || fail "1 payload: no CLAP inside the bundle ($clap)"

# ---- 2 signature
echo "== 2 signature"
if [ "$unsigned_ok" = 1 ]; then
  echo "SKIPPED (--unsigned-ok): the package signature, spctl, stapler and the Developer ID signature of the bundle were NOT checked."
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
  for code in "$b" "$clap"; do
    ci=$(codesign -dvv "$code" 2>&1)
    if need_value "2 signature: codesign -dvv $(basename "$code")" "$ci"; then
      printf '%s\n' "$ci" | grep -q 'Authority=Developer ID Application' && ok "$(basename "$code"): Developer ID Application" || fail "2 signature: $(basename "$code") is not signed with a Developer ID Application certificate"
      printf '%s\n' "$ci" | grep -q 'flags=.*runtime' && ok "$(basename "$code"): hardened runtime" || fail "2 signature: $(basename "$code") has no hardened runtime flag"
      printf '%s\n' "$ci" | grep -q '^Timestamp=' && ok "$(basename "$code"): secure timestamp" || fail "2 signature: $(basename "$code") has no secure timestamp"
    fi
  done
fi

# ---- 3 bundle
echo "== 3 bundle"
if [ -d "$b" ]; then
  cs=$(codesign --verify --deep --strict --verbose=2 "$b" 2>&1); csrc=$?
  if [ $csrc = 0 ]; then ok "codesign --verify --deep --strict passes on $bundle_name"; else fail "3 bundle: codesign --verify failed (rc=$csrc): $(printf '%s\n' "$cs" | head -n 2 | tr '\n' ' ')"; fi
fi
nbin=0
for dir in "$b/Contents/MacOS" "$clap/Contents/MacOS"; do
  for f in "$dir"/*; do
    [ -f "$f" ] || continue
    nbin=$((nbin + 1))
    archs=$(lipo -archs "$f" 2>&1)
    short=${f#"$payload"/}
    if printf ' %s ' "$archs" | grep -q ' arm64 ' && printf ' %s ' "$archs" | grep -q ' x86_64 '; then ok "lipo: $short is $archs"; else fail "3 bundle: lipo names '$archs' for $short (want arm64 and x86_64)"; fi
  done
done
[ "$nbin" -gt 0 ] && ok "$nbin binaries checked" || fail "3 bundle: no binary found in the bundle"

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
  if need_value "4 version: PackageInfo version" "$pkgver"; then
    if [ "$pkgver" = "$want" ]; then ok "package version $pkgver"; else fail "4 version: the package says $pkgver, the app $want"; fi
  fi
  for p in "$b" "$clap"; do
    for key in CFBundleShortVersionString CFBundleVersion; do
      v=$("$pb" -c "Print :$key" "$p/Contents/Info.plist" 2>/dev/null)
      if need_value "4 version: $key of $(basename "$p")" "$v"; then
        if [ "$v" = "$want" ]; then ok "$(basename "$p") $key $v"; else fail "4 version: $(basename "$p") $key is $v, the app $want"; fi
      fi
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
