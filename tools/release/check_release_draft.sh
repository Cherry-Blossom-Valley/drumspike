#!/bin/sh
# #1021: check the DRAFT release of a tag, before a maintainer publishes it. It downloads the assets
# into a temp folder and never installs.
#   tools/release/check_release_draft.sh vX.Y.Z
# Checks: the release is a draft; the assets are exactly Drum-Spike_<version>.pkg and SHA256SUMS;
# SHA256SUMS names the installer only and the sum matches; check_plugin_pkg.sh passes strict with the
# version and the sums, and the installer holds the app; the release text names the version and the
# installer and passes tools/check_private.py. The last line is PASS or FAIL.
# It needs the gh login of a maintainer, macOS, and DRUMSPIKE_PRIVATE_WORDS (check_private).
# DRUMSPIKE_GH_REPO=<owner>/<name> selects another repository.
set -u

[ $# = 1 ] || { echo "usage: check_release_draft.sh vX.Y.Z" >&2; exit 64; }
tag=$1
case "$tag" in
  v[0-9]*.[0-9]*.[0-9]*) ;;
  *) echo "usage: check_release_draft.sh vX.Y.Z" >&2; exit 64 ;;
esac
version=${tag#v}
repo=${DRUMSPIKE_GH_REPO:-Cherry-Blossom-Valley/drumspike}
root=$(cd "$(dirname "$0")/../.." && pwd)
asset="Drum-Spike_${version}.pkg"
fails=0

ok() { echo "ok:   $*"; }
fail() { echo "FAIL: $*"; fails=$((fails + 1)); }
finish() {
  if [ "$fails" = 0 ]; then echo "PASS"; exit 0; fi
  echo "FAIL: $fails check(s) failed"
  exit 1
}

tmp=$(mktemp -d "${TMPDIR:-/tmp}/check-release-draft.XXXXXX") || exit 1
trap 'rm -rf "$tmp"' EXIT INT TERM
mkdir "$tmp/assets"

draft=$(gh release view "$tag" --repo "$repo" --json isDraft --jq .isDraft) || { fail "gh cannot read the release $tag of $repo"; finish; }
if [ "$draft" = true ]; then ok "$tag is a draft"; else fail "$tag is not a draft (isDraft: $draft)"; fi

names=$(gh release view "$tag" --repo "$repo" --json assets --jq '.assets[].name' | LC_ALL=C sort)
wanted=$(printf '%s\n%s' "$asset" SHA256SUMS | LC_ALL=C sort)
if [ "$names" = "$wanted" ]; then
  ok "assets: $asset and SHA256SUMS, nothing else"
else
  fail "assets are '$(echo "$names" | tr '\n' ' ')' (want $asset and SHA256SUMS)"
fi

gh release download "$tag" --repo "$repo" --dir "$tmp/assets" >/dev/null || { fail "gh cannot download the assets"; finish; }
pkg="$tmp/assets/$asset"
sums="$tmp/assets/SHA256SUMS"
[ -f "$pkg" ] && [ -f "$sums" ] || { fail "no $asset or no SHA256SUMS in the download"; finish; }

listed=$(awk '{f=$2; sub(/^\*/,"",f); print f}' "$sums")
if [ "$listed" = "$asset" ]; then ok "SHA256SUMS names $asset only"; else fail "SHA256SUMS names '$(echo "$listed" | tr '\n' ' ')' (want $asset only)"; fi

# strict; the sums line is its check 5
if report=$("$root/tools/release/check_plugin_pkg.sh" --arch arm64 --version "$version" --sums "$sums" "$pkg"); then
  printf '%s\n' "$report"
  ok "the installer passes the strict check"
  if printf '%s\n' "$report" | grep -F -q "ok:   Drum Spike.app: install location"; then
    ok "the installer holds the app"
  else
    fail "the installer does not hold Drum Spike.app"
  fi
else
  printf '%s\n' "$report"
  fail "the installer fails check_plugin_pkg.sh"
fi

if gh release view "$tag" --repo "$repo" --json body --jq .body >"$tmp/body.md"; then
  if grep -F -q "Drum Spike $version" "$tmp/body.md"; then ok "the text names the version"; else fail "the release text does not name 'Drum Spike $version'"; fi
  if grep -F -q "$asset" "$tmp/body.md"; then ok "the text names $asset"; else fail "the release text does not name $asset"; fi
  (cd "$root" && uv run python tools/check_private.py --text-file "$tmp/body.md")
  rc=$?
  if [ $rc = 0 ]; then ok "check_private passes on the release text"; else fail "check_private on the release text: rc $rc (2 = DRUMSPIKE_PRIVATE_WORDS is unset)"; fi
else
  fail "gh cannot read the release text"
fi
finish
