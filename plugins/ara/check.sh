#!/bin/zsh
# The M1a gate of ticket #525 (DAW plugin: the plugin analyses the host's tracks with the
# Drum Spike service, ARA; since M1b with an editor page). One self-contained script:
#
#   ./check.sh deps    fetch the third-party parts into .deps (the ARA SDK 2.3.0 API
#                      headers for bindgen, the ARA examples with their companion SDKs
#                      for the independent test host, clap-wrapper 0.18.0 (pinned commit; the AAX patches)
#                      and the ARA examples patch of patches/, pluginval 1.0.4 with a pinned SHA-256,
#                      clap-validator 0.4.1) and both macOS Rust targets. DS_ARA_DEPS
#                      overrides the folder.
#   ./check.sh build   (M1d1: two variants of the plugin crate: the gate variant with the cargo
#                      feature test-switches and the delivery variant without it, in
#                      .deps/delivery; the version of Cargo.toml in every bundle; every
#                      bundle signed ad hoc as the last step, inner first)
#                      the universal CLAP (arm64 + x86_64, joined with lipo - the script
#                      fails when lipo -info does not name both), the self-contained
#                      wrapped VST3 (the CLAP is copied inside the bundle, the wrapper
#                      finds it there without CLAP_PATH), the test host ara-host, the
#                      ARATestHost of the ARA SDK examples (native arch) and the
#                      workspace service_tool for the compare.
#   ./check.sh check   the gate: ./check.py all (fixture, reference, identity on the CLAP
#                      and on the plugin inside the VST3, regions, archive, notes,
#                      threads, conformance in the ARATestHost, files, pluginval,
#                      clap-validator, universal, standalone, crate trio, workspace trio).
#   ./check.sh stage <stage>...   only these stages of check.py, with the environment of `check`
#   ./check.sh all     deps, build, check
#   ./check.sh affected [<ref>]   deps, build, then only the stages that the change against <ref>
#                      (default origin/main) needs, plus the smoke list (gate_areas.json; README.md,
#                      "Targeted gate"). Not for a release.
#   DS_ARA_FRONT_LOG=<file> ./check.sh ...   (#670, diagnosis) a line in <file> at every change of the app in front
#   DS_ARA_BUSY_USER=1 ./check.sh stage <stage>...   (#670) the busy-user mode: a helper process of the gate (ara-host busy-user)
#                      is the active app with the key window while the stages run (README.md, "The test window and the keyboard")
#   DS_ARA_NO_DISPLAY_HOLD=1 ./check.sh ...   (#842) no display hold: check, stage and all run under caffeinate -dis otherwise
#   DS_ARA_DISPLAY_TEST=asleep ./check.sh stage <stage>...   (#842) the display probe says the display is off: a FAIL line ends with the display note
#   ./check.sh guard   only the start guard: fails when a fault or test switch of
#                      switches.json is set in the caller's environment (every mode runs it)
#
# The cache folder the plugin writes below is named in README.md
# (~/Library/Caches/DrumSpike/ARA); the check overrides it with DS_ARA_CACHE into out/
# and proves the plugin writes nothing else (check.py, stage files).
#
# Heavy: run this under the host lock.
set -u
cd "$(dirname "$0")" || exit 2
ROOT=$(pwd)/../..
DEPS=${DS_ARA_DEPS:-$PWD/.deps}
OUT=$PWD/out
CLT=$(xcode-select -p)                             # the command line tools, no Xcode needed
CALLER_TARGET=${CARGO_TARGET_DIR:-$ROOT/target}    # the caller's warm dir, if one is set
export CARGO_TARGET_DIR=$PWD/target                # the plugin builds alone in its own dir
WS_TARGET=${WS_CARGO_TARGET_DIR:-$CALLER_TARGET}   # the workspace keeps the caller's dir
TOOLS=${DS_SPIKE_TOOLS:-$WS_TARGET/release}
CLAP=$DEPS/DrumSpikeAra.clap
VST3=$DEPS/build-wrapper/DrumSpikeAra.vst3
# the delivery variant (no fault or test switch is read): the same wrapper and the CLAP built
# without the cargo feature test-switches; the proof stages and pluginval run on it as well
DELIVERY_CLAP=$DEPS/delivery/DrumSpikeAra.clap
DELIVERY_VST3=$DEPS/delivery/DrumSpikeAra.vst3
# the AUv2 (#787): the same wrapper pattern, the CLAP inside; component codes in au/CMakeLists.txt
AU=$DEPS/build-au/DrumSpikeAra.component
DELIVERY_AU=$DEPS/delivery/DrumSpikeAra.component
# the version of the plugin crate: the one source of the version of every bundle
VERSION=$(/usr/bin/awk -F'"' '/^\[package\]/{p=1;next} /^\[/{p=0} p && /^version *=/{print $2; exit}' Cargo.toml)
[[ -n $VERSION ]] || { echo "FAIL: no version in Cargo.toml"; exit 2; }
# SHA-256 of https://github.com/Tracktion/pluginval/releases/download/v1.0.4/pluginval_macOS.zip
PLUGINVAL_SHA256=3c4c533bda0c5059eea3ddaea752d757ee2025041f0f47e6bcb0e87f6082b29f
# the commit of the tag v0.18.0 of https://github.com/free-audio/clap-wrapper
CLAP_WRAPPER_COMMIT=c3a2531a5e66572b4246fc64271e2103d0de37bb
# the commit of the tag AudioUnitSDK-1.1.0 of https://github.com/apple/AudioUnitSDK
AUDIOUNIT_SDK_COMMIT=53a9a2008aae7fb1b0a9f093dd523b9b12f6c0d9
rc=0

deps() {
  mkdir -p $DEPS || return 1
  rustup target add aarch64-apple-darwin x86_64-apple-darwin || return 1
  # the ARA 2.3.0 API headers for bindgen ($ARA_API_DIR/ARAInterface.h). ARA_API is a
  # submodule of the ARA_SDK repo (releases/2.3.0), not a folder of the main repo:
  # check out the pinned ARA_API after the clone (the examples and library submodules
  # follow below, for the independent test host).
  if [[ ! -f $DEPS/ARA_SDK/ARA_API/ARAInterface.h ]]; then
    rm -rf "$DEPS/ARA_SDK"
    git clone --depth 1 --branch releases/2.3.0 https://github.com/Celemony/ARA_SDK "$DEPS/ARA_SDK" || return 1
    git -C "$DEPS/ARA_SDK" submodule update --init --depth 1 ARA_API || return 1
  fi
  if [[ ! -f $DEPS/ARA_SDK/ARA_API/ARAInterface.h ]]; then
    echo "ARA_SDK: no ARA_API/ARAInterface.h after the clone"; return 1
  fi
  # the examples of the ARA SDK for the independent conformance run (the S1 pattern of
  # plugins/ara-spike, do not change that folder): ARA_Examples and ARA_Library are
  # further submodules of the SDK and the examples import ARA_Library unconditionally;
  # the companion API SDK goes next to them - the CLAP 1.1.9 headers (the version the
  # ARA SDK's own installer pins) and the VST3 SDK v3.8.0_build_66 (the loader of the
  # host needs ARA_ENABLE_VST3; 3.8.0 is the tag clap-wrapper fetches, and the VST3 SDK
  # is MIT only from 3.8.0). The patch of patches/ is the S1 one, applied to the clone.
  if [[ ! -f $DEPS/ARA_SDK/ARA_Examples/CMakeLists.txt ]]; then
    # the guard is on a file, not the dir: a fresh clone of the SDK leaves the submodule
    # dirs behind as empty placeholders, and an empty dir is no checkout
    git -C "$DEPS/ARA_SDK" submodule update --init --depth 1 --recursive ARA_Examples || return 1
  fi
  if [[ ! -f $DEPS/ARA_SDK/ARA_Library/README.md ]]; then
    git -C "$DEPS/ARA_SDK" submodule update --init --depth 1 --recursive ARA_Library || return 1
  fi
  if [[ ! -d $DEPS/ARA_SDK/clap/include/clap ]]; then
    git clone --depth 1 --branch 1.1.9 https://github.com/free-audio/clap "$DEPS/ARA_SDK/clap" || return 1
  fi
  if [[ ! -d $DEPS/ARA_SDK/vst3sdk/pluginterfaces ]]; then
    git clone --depth 1 --shallow-submodules --single-branch --no-tags --branch v3.8.0_build_66 https://github.com/steinbergmedia/vst3sdk.git "$DEPS/ARA_SDK/vst3sdk" || return 1
    git -C "$DEPS/ARA_SDK/vst3sdk" submodule update --init --depth=1 --single-branch -- base cmake pluginterfaces public.sdk || return 1
  fi
  local ex=$DEPS/ARA_SDK/ARA_Examples
  if git -C $ex apply --check $PWD/patches/ara-examples-2.3.0.patch 2>/dev/null; then
    git -C $ex apply $PWD/patches/ara-examples-2.3.0.patch || return 1
  fi
  # the hard check after the apply: git apply --check skips preimage files that do not
  # exist (exit 0 on an empty tree), so the marker is the proof, fresh or already applied
  grep -q 'spike:' $ex/CMakeLists.txt || { echo "ARA_Examples: the patch is neither applicable nor applied"; return 1; }
  # #787: the second patch of the examples - the test host registers an AUv2 bundle for its own
  # process only (DS_ARA_AU_BUNDLE), so the gate never installs a component in a plug-in folder
  # an older form of this patch in the tree: back to the original file (no other patch touches it)
  if ! grep -q 'spike: the registered component itself' $ex/ExamplesCommon/PlugInHosting/AudioUnitLoader.m; then
    git -C $ex checkout -q -- ExamplesCommon/PlugInHosting/AudioUnitLoader.m || return 1
  fi
  if git -C $ex apply --check $PWD/patches/ara-examples-2.3.0-au-local.patch 2>/dev/null; then
    git -C $ex apply $PWD/patches/ara-examples-2.3.0-au-local.patch || return 1
  fi
  grep -q 'spike: the registered component itself' $ex/ExamplesCommon/PlugInHosting/AudioUnitLoader.m || { echo "ARA_Examples: the AU patch is neither applicable nor applied"; return 1; }
  # clap-wrapper 0.18.0, pinned by the commit of the tag (the tag is checked against it)
  if [[ ! -d $DEPS/clap-wrapper ]]; then
    git clone --depth 1 --branch v0.18.0 https://github.com/free-audio/clap-wrapper $DEPS/clap-wrapper || return 1
  fi
  [[ $(git -C $DEPS/clap-wrapper rev-parse HEAD) == $CLAP_WRAPPER_COMMIT ]] || { echo "clap-wrapper: HEAD is not $CLAP_WRAPPER_COMMIT (0.18.0)"; return 1; }
  # Four patches of the AAX wrapper files (the VST3 and AU builds do not compile them):
  # #923, #927: every transport flag is cleared on each block and set only if its host call
  # succeeded; the view path has null checks. Then: a CLAP without optional extensions (latency,
  # params) and without note ports, so also one in a host without ARA, neither crashes at the
  # instance init nor on the render path. Then: optional extension points (extension.h): a build
  # can add its own sources; without them the wrapper behaves as before. Then: #998, clean short
  # names ("Drum Spike", "DrumSpike") for a narrow host field; #1005: no name longer than these. Applied once, in this
  # order; the greps are the check. A tree with an older form or only some of them: back to the
  # original files first.
  local cw=$DEPS/clap-wrapper
  if ! grep -q 'is set only if its host call succeeded' $cw/src/detail/aax/process.cpp ||
     ! grep -q 'latency extension is optional' $cw/src/detail/aax/wrapper.cpp ||
     ! grep -q 'CLAPAAX::extension::initialize' $cw/src/detail/aax/wrapper.cpp ||
     ! grep -q 'cleanNames(clapDescriptor->name)' $cw/src/detail/aax/wrapper.cpp ||
     ! grep -q 'GetTimelineSelectionStartPosition' $cw/src/detail/aax/process.cpp; then
    git -C $cw checkout -q -- src/detail/aax cmake/wrap_aax.cmake || return 1
    git -C $cw clean -q -f -- src/detail/aax/extension.h
    git -C $cw apply $PWD/patches/clap-wrapper-0.18.0-aax-transport.patch || return 1
    git -C $cw apply $PWD/patches/clap-wrapper-0.18.0-aax-instantiate.patch || return 1
    git -C $cw apply $PWD/patches/clap-wrapper-0.18.0-aax-extension-points.patch || return 1
    # #1032: a stopped host reports the place the next play starts from, not its last play position
    git -C $cw apply $PWD/patches/clap-wrapper-0.18.0-aax-stopped-position.patch || return 1
    git -C $cw apply $PWD/patches/clap-wrapper-0.18.0-aax-short-names.patch || return 1
  fi
  grep -q 'is set only if its host call succeeded' $cw/src/detail/aax/process.cpp &&
    grep -q 'latency extension is optional' $cw/src/detail/aax/wrapper.cpp &&
    grep -q 'CLAPAAX::extension::initialize' $cw/src/detail/aax/wrapper.cpp &&
    grep -q 'cleanNames(clapDescriptor->name)' $cw/src/detail/aax/wrapper.cpp || { echo "clap-wrapper: the AAX patches are not applied"; return 1; }
  # Apple's AudioUnitSDK 1.1.0 (Apache-2.0) for the AUv2 wrapper, pinned by the commit of the tag
  if [[ ! -d $DEPS/AudioUnitSDK ]]; then
    git clone --depth 1 --branch AudioUnitSDK-1.1.0 https://github.com/apple/AudioUnitSDK $DEPS/AudioUnitSDK || return 1
  fi
  [[ $(git -C $DEPS/AudioUnitSDK rev-parse HEAD) == $AUDIOUNIT_SDK_COMMIT ]] || { echo "AudioUnitSDK: HEAD is not $AUDIOUNIT_SDK_COMMIT (1.1.0)"; return 1; }
  if [[ ! -x $DEPS/pluginval.app/Contents/MacOS/pluginval ]]; then
    curl -sL -o $DEPS/pluginval.zip https://github.com/Tracktion/pluginval/releases/download/v1.0.4/pluginval_macOS.zip || return 1
    local got
    got=$(shasum -a 256 $DEPS/pluginval.zip | cut -d' ' -f1) || return 1
    [[ $got == $PLUGINVAL_SHA256 ]] || { echo "pluginval.zip: sha256 $got is not $PLUGINVAL_SHA256"; return 1; }
    (cd $DEPS && unzip -oq pluginval.zip) || return 1
    xattr -dr com.apple.quarantine $DEPS/pluginval.app 2>/dev/null
  fi
  if [[ ! -d $DEPS/clap-validator-src ]]; then
    git clone --depth 1 --branch 0.4.1 https://github.com/free-audio/clap-validator $DEPS/clap-validator-src || return 1
  fi
  if [[ ! -x $DEPS/clap-validator-src/target/release/clap-validator ]]; then
    # its own target folder: the exported CARGO_TARGET_DIR is the plugin's
    CARGO_TARGET_DIR=$DEPS/clap-validator-src/target cargo build --release --manifest-path $DEPS/clap-validator-src/Cargo.toml || return 1
  fi
  echo "deps: ok in $DEPS"
}

# The universal CLAP bundle at $1, built with the cargo features $2 (none when empty): both
# macOS targets joined with lipo (the script fails unless lipo -info names both), the bundle
# files with the version of the plugin crate, the editor page, a copy of static/ (read, never
# changed). The gate build has the feature test-switches, the delivery build none.
make_clap() {
  local dest=$1 feat=$2
  local -a fargs
  fargs=()
  [[ -n $feat ]] && fargs=(--features $feat)
  ARA_API_DIR=$DEPS/ARA_SDK/ARA_API LIBCLANG_PATH=$CLT/usr/lib cargo build --release --locked --target x86_64-apple-darwin $fargs || return 1
  ARA_API_DIR=$DEPS/ARA_SDK/ARA_API LIBCLANG_PATH=$CLT/usr/lib cargo build --release --locked --target aarch64-apple-darwin $fargs || return 1
  rm -rf $dest
  mkdir -p $dest/Contents/MacOS
  cp Info.plist $dest/Contents/Info.plist
  # the one version: Cargo.toml (the ARA factory and the CLAP descriptor read it at compile time)
  /usr/libexec/PlistBuddy -c "Set :CFBundleVersion $VERSION" -c "Set :CFBundleShortVersionString $VERSION" $dest/Contents/Info.plist || return 1
  lipo -create target/x86_64-apple-darwin/release/libdrumspike_ara.dylib \
             target/aarch64-apple-darwin/release/libdrumspike_ara.dylib \
       -output $dest/Contents/MacOS/DrumSpikeAra || return 1
  local arches
  arches=$(lipo -info $dest/Contents/MacOS/DrumSpikeAra) || return 1
  [[ $arches == *arm64* && $arches == *x86_64* ]] || { echo "FAIL: lipo -info does not name arm64 and x86_64: $arches"; return 1; }
  # M1b2: the editor page inside the bundle; the embed into the VST3 copies the whole bundle
  mkdir -p $dest/Contents/Resources
  ditto $ROOT/static $dest/Contents/Resources/page || return 1
}

# Ad-hoc signing (a real identity is M2), the LAST step of the build: the CLAP inside the VST3
# first, then the VST3 (a signature seals what is inside, so a later change of the bundle
# breaks it). $1 is a VST3 with its CLAP inside; the loose CLAP at $2, if given, is signed too.
sign_bundles() {
  local vst3=$1 clap=${2:-}
  xattr -cr $vst3 2>/dev/null
  codesign --force -s - $vst3/Contents/PlugIns/DrumSpikeAra.clap || return 1
  codesign --force -s - $vst3 || return 1
  if [[ -n $clap ]]; then
    xattr -cr $clap 2>/dev/null
    codesign --force -s - $clap || return 1
  fi
}

# The same for an AU: the CLAP inside first, then the component. $1 is the component.
sign_au() {
  local au=$1
  xattr -cr $au 2>/dev/null
  codesign --force -s - $au/Contents/PlugIns/DrumSpikeAra.clap || return 1
  codesign --force -s - $au || return 1
}

# The wrapped AUv2 (universal, with the ARA tag in its Info.plist) from clap-wrapper 0.18.0,
# built once with the gate CLAP inside, then the delivery component with the delivery CLAP.
build_au() {
  # always a clean folder: the wrapper copies the generated Info.plist (with the ARA tag) in a
  # step of the first build only, and a later cmake run would leave the plain plist of cmake
  rm -rf $DEPS/build-au
  cmake -S $PWD/au -B $DEPS/build-au \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_ARCHITECTURES="x86_64;arm64" \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=12.0 \
    -DCLAP_WRAPPER_DOWNLOAD_DEPENDENCIES=TRUE -DCLAP_WRAPPER_OUTPUT_NAME=DrumSpikeAra \
    -DCLAP_WRAPPER_BUNDLE_VERSION=$VERSION -DDS_AU_VERSION=$VERSION \
    -DDS_CLAP_WRAPPER_DIR=$DEPS/clap-wrapper -DDS_EMBEDDED_CLAP=$CLAP \
    -DAUDIOUNIT_SDK_ROOT=$DEPS/AudioUnitSDK || return 1
  cmake --build $DEPS/build-au --config Release || return 1
  [[ -d $AU ]] || { echo "no .component in $DEPS/build-au"; return 1; }
  rm -rf $AU/Contents/PlugIns/DrumSpikeAra.clap $AU/Contents/_CodeSignature
  mkdir -p $AU/Contents/PlugIns
  cp -R $CLAP $AU/Contents/PlugIns/DrumSpikeAra.clap || return 1
  rm -rf $DELIVERY_AU
  ditto $AU $DELIVERY_AU || return 1
  rm -rf $DELIVERY_AU/Contents/PlugIns/DrumSpikeAra.clap
  cp -R $DELIVERY_CLAP $DELIVERY_AU/Contents/PlugIns/DrumSpikeAra.clap || return 1
  # the wrapper writes "sandboxSafe" = true into the entry (no option, fixed in its build helper);
  # the plugin starts a service process, and the role models of Logic have no such key
  local b
  for b in $AU $DELIVERY_AU; do
    /usr/bin/plutil -remove AudioComponents.0.sandboxSafe $b/Contents/Info.plist || return 1
  done
}

build() {
  # the workspace release binary (service_tool) for the byte compares
  CARGO_TARGET_DIR=$WS_TARGET cargo build --release --locked --manifest-path $ROOT/Cargo.toml -p drumspike-devtools --bin service_tool || return 1
  # the gate variant first (cargo feature test-switches), then the delivery variant (no fault or
  # test switch is read): the loose dylibs that stay in target/<triple>/release are the LAST
  # build, so they are the delivery variant. Only the plugin crate is built twice, the
  # dependencies once.
  make_clap $CLAP test-switches || return 1
  make_clap $DELIVERY_CLAP "" || return 1
  # the test host runs natively on this machine, with the test switches
  ARA_API_DIR=$DEPS/ARA_SDK/ARA_API LIBCLANG_PATH=$CLT/usr/lib cargo build --release --locked --features test-switches --bin ara-host || return 1
  # the wrapped VST3 from clap-wrapper (universal as well) ...
  cmake -S $DEPS/clap-wrapper -B $DEPS/build-wrapper \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_ARCHITECTURES="x86_64;arm64" \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=12.0 \
    -DCLAP_WRAPPER_DOWNLOAD_DEPENDENCIES=TRUE -DCLAP_WRAPPER_OUTPUT_NAME=DrumSpikeAra \
    -DCLAP_WRAPPER_BUNDLE_VERSION=$VERSION \
    -DCLAP_WRAPPER_BUNDLE_IDENTIFIER=com.cherryblossomvalley.drumspike.ara.vst3 || return 1
  cmake --build $DEPS/build-wrapper --config Release || return 1
  [[ -d $DEPS/build-wrapper/DrumSpikeAra.vst3 ]] || { echo "no .vst3 in $DEPS/build-wrapper"; return 1; }
  # ... made self-contained: the CLAP goes inside the bundle, where the wrapper searches
  # first (Contents/PlugIns). No CLAP_PATH anywhere in the check: the embed is the proof.
  rm -rf $VST3/Contents/PlugIns $VST3/Contents/_CodeSignature
  mkdir -p $VST3/Contents/PlugIns
  cp -R $CLAP $VST3/Contents/PlugIns/DrumSpikeAra.clap || return 1
  # the delivery bundle: the same wrapper, the CLAP without the test switches inside
  rm -rf $DEPS/delivery/DrumSpikeAra.vst3
  mkdir -p $DEPS/delivery
  ditto $VST3 $DELIVERY_VST3 || return 1
  rm -rf $DELIVERY_VST3/Contents/PlugIns/DrumSpikeAra.clap
  cp -R $DELIVERY_CLAP $DELIVERY_VST3/Contents/PlugIns/DrumSpikeAra.clap || return 1
  build_au || return 1
  # the independent test host of the ARA SDK examples (the S1 build, plugins/ara-spike):
  # native to this machine, Debug, with the versioned SDK. XCODE_VERSION/SDKROOT also as
  # env: the SDK's CMake probes xcodebuild unless the env var is set, and this host has
  # only the command line tools, no Xcode.
  local host_arch host_sdk
  host_arch=$(uname -m)
  host_sdk=$(/usr/bin/xcrun -sdk macosx --show-sdk-path)
  host_sdk=${host_sdk:A}
  SDKROOT=$host_sdk XCODE_VERSION=16.0 cmake -S $DEPS/ARA_SDK/ARA_Examples -B $DEPS/build-examples \
    -DARA_SETUP_DEBUGGING=OFF -DCMAKE_BUILD_TYPE=Debug \
    -DCMAKE_OSX_ARCHITECTURES=$host_arch -DCMAKE_OSX_SYSROOT=$host_sdk -DXCODE_VERSION=16.0 || return 1
  SDKROOT=$host_sdk XCODE_VERSION=16.0 cmake --build $DEPS/build-examples --config Debug --target ARATestHost --parallel || return 1
  [[ -x $DEPS/build-examples/bin/Debug/ARATestHost ]] || { echo "no ARATestHost in $DEPS/build-examples"; return 1; }
  # the signature is the LAST step: any later change of a bundle breaks the seal
  sign_bundles $VST3 $CLAP || return 1
  sign_bundles $DELIVERY_VST3 $DELIVERY_CLAP || return 1
  sign_au $AU || return 1
  sign_au $DELIVERY_AU || return 1
  echo "build: ok ($CLAP, $VST3 with the CLAP inside, $PWD/target/release/ara-host, $DEPS/build-examples/bin/Debug/ARATestHost)"
}

# The targeted gate: the selection first (a bad ref fails before the build), then as `all`.
affected() {
  local ref=$1 stages
  /usr/bin/python3 -I check.py select --base $ref || return 2
  stages=$(/usr/bin/python3 -I check.py select --base $ref --stages) || return 2
  [[ -n $stages ]] || { echo "FAIL: select gave no stage"; return 2; }
  deps || return 1
  build || return 1
  if [[ $stages == all ]]; then check; else check ${=stages}; fi
}

check() {
  # TOOLS and WS_TARGET pass through: check.py must see the workspace release dir even
  # though the exported CARGO_TARGET_DIR above points the plugin at its own ./target.
  # $@ is the stage list of check.py (all when empty): `check.sh stage <stage>...` (#570,
  # used by load_runs.sh) runs a stage with exactly this environment and interpreter.
  DS_SPIKE_TOOLS=$TOOLS WS_CARGO_TARGET_DIR=$WS_TARGET \
    DS_ARA_TESTHOST=$DEPS/build-examples/bin/Debug/ARATestHost ARA_API_DIR=$DEPS/ARA_SDK/ARA_API \
    LIBCLANG_PATH=$CLT/usr/lib /usr/bin/python3 -I check.py "${@:-all}" || return 1
}

# A fault or test switch of the plugin (switches.json, the one list the README and
# check.py use as well) in the caller's environment would bend a normal run: refuse it
# before anything runs. The check sets its own switches per run, never through the caller.
guard() {
  local bad
  bad=$(/usr/bin/python3 -I - "$PWD/switches.json" <<'PY'
import json, os, sys
names = [e["name"] for e in json.load(open(sys.argv[1])) if e["kind"] in ("fault", "scenario")]
print(" ".join(n for n in names if n in os.environ))
PY
  ) || return 2
  if [[ -n $bad ]]; then
    echo "FAIL: a fault or test switch is set in the environment: $bad (unset it; the check sets its own)"
    return 1
  fi
}
guard || exit $?

# #842: the editor stages need the display on (a page on a display that is off never shows, and every stage then
# waits for its timeout). A keep-awake hold stops system sleep, not display sleep: the script holds the display
# itself for the whole run (caffeinate -d -i -s, ended with the script). DS_ARA_NO_DISPLAY_HOLD=1 runs without it.
case ${1:-all} in
  check|stage|all|affected)
    if [[ ${DS_ARA_DISPLAY_HELD:-} != 1 && ${DS_ARA_NO_DISPLAY_HOLD:-} != 1 ]]; then
      # the re-run inherits the exported CARGO_TARGET_DIR of the plugin: hand it the workspace dir, or the workspace builds a second time in the plugin dir
      DS_ARA_DISPLAY_HELD=1 WS_CARGO_TARGET_DIR=$WS_TARGET exec /usr/bin/caffeinate -dis "$PWD/check.sh" "$@"
    fi ;;
esac

case ${1:-all} in
  guard) ;;
  deps) deps || rc=1 ;;
  build) build || rc=1 ;;
  check) check || rc=1 ;;
  stage) shift; [[ $# -gt 0 ]] || { echo "usage: check.sh stage <stage>..."; exit 64; }; check "$@" || rc=1 ;;
  all) deps || rc=1; [[ $rc = 0 ]] && build || rc=1; [[ $rc = 0 ]] && check || rc=1 ;;
  affected) affected ${2:-origin/main} || rc=1 ;;
  *) echo "usage: check.sh deps|build|check|all|affected|guard"; rc=64 ;;
esac
exit $rc
