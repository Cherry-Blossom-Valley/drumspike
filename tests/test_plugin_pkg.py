"""#511 #993: the installer package (the plugins and, optionally, the app). build_plugin_pkg.sh and check_plugin_pkg.sh run on small fake
VST3, AU and AAX bundles (real Mach-O made with clang, signed ad hoc) and UNSIGNED packages: this host
has no Developer ID Installer identity, so the signed path is proved only by --dry-run order and by the
strict check failing on the unsigned package. Every planted fault must FAIL the check; an unsigned
package passes only with --unsigned-ok, and that run says what it skipped. Nothing is installed."""
import hashlib
import os
import plistlib
import re
import shutil
import subprocess
import sys

import pytest

from helpers import ROOT

pytestmark = pytest.mark.skipif(
    sys.platform != "darwin" or not all(shutil.which(t) for t in ("clang", "pkgbuild", "productbuild", "lipo", "codesign")),
    reason="the package tools run on macOS with the command line tools")

BUILD = ROOT / "tools/release/build_plugin_pkg.sh"
CHECK = ROOT / "tools/release/check_plugin_pkg.sh"
LOCATION = "/Library/Audio/Plug-Ins/VST3"
AU_LOCATION = "/Library/Audio/Plug-Ins/Components"
AAX_LOCATION = "/Library/Application Support/Avid/Audio/Plug-Ins"
APP_LOCATION = "/Applications"
FAKE_SIGN = {"DRUMSPIKE_SIGN_IDENTITY": "Developer ID Application: Test Only (TEST000000)",
             "DRUMSPIKE_INSTALLER_IDENTITY": "Developer ID Installer: Test Only (TEST000000)",
             "DRUMSPIKE_NOTARY_PROFILE": "test-only-profile"}


def app_version():
    text = (ROOT / "apps/desktop/src-tauri/tauri.conf.json").read_text()
    return re.search(r'"version":\s*"([^"]+)"', text).group(1)


VERSION = app_version()


def run(cmd, **kw):
    return subprocess.run([str(c) for c in cmd], capture_output=True, text=True, timeout=300, **kw)


def make_binary(path, archs):
    path.parent.mkdir(parents=True, exist_ok=True)
    src = path.parent / "x.c"
    src.write_text("int drumspike_fake(void) { return 1; }\n")
    slices = []
    for a in archs:
        o = path.parent / f"x-{a}.dylib"
        r = run(["clang", "-arch", a, "-dynamiclib", "-o", o, src])
        assert r.returncode == 0, r.stderr
        slices.append(o)
    r = run(["lipo", "-create", *slices, "-output", path]) if len(slices) > 1 else run(["cp", slices[0], path])
    assert r.returncode == 0, r.stderr
    for f in [src, *slices]:
        f.unlink()


def make_bundle(dest, version=VERSION, archs=("arm64", "x86_64"), sign=True, inner=True):
    """A bundle with the CLAP inside, like plugins/ara/check.sh build makes it (inner=False: none)."""
    clap = dest / "Contents/PlugIns/DrumSpikeAra.clap"
    for base in (dest, clap) if inner else (dest,):
        (base / "Contents").mkdir(parents=True, exist_ok=True)
        info = {"CFBundleExecutable": "DrumSpikeAra", "CFBundleIdentifier": "test.drumspike.fake",
                "CFBundlePackageType": "BNDL", "CFBundleVersion": version, "CFBundleShortVersionString": version}
        (base / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
        make_binary(base / "Contents/MacOS/DrumSpikeAra", archs)
    if sign:
        if inner:
            assert run(["codesign", "--force", "-s", "-", clap]).returncode == 0
        assert run(["codesign", "--force", "-s", "-", dest]).returncode == 0
    return dest


def make_pkg(tmp_path, name, bundle=None, extra=None, location=LOCATION, pkgversion=VERSION, scripts=None,
             relocatable=False, hostarchs="arm64,x86_64"):
    """An unsigned product package with pkgbuild/productbuild, with the planted fault named by the arguments."""
    work = tmp_path / f"pkg-{name}"
    root = work / "root"
    root.mkdir(parents=True)
    subprocess.run(["ditto", str(bundle), str(root / "DrumSpikeAra.vst3")], check=True)
    for rel in extra or []:
        (root / rel).write_text("extra\n")
    cmd = ["pkgbuild", "--root", root, "--identifier", "test.drumspike.ara.pkg", "--version", pkgversion,
           "--install-location", location, "--ownership", "recommended"]
    plist = work / "c.plist"
    assert run(["pkgbuild", "--analyze", "--root", root, plist]).returncode == 0
    run(["/usr/libexec/PlistBuddy", "-c", "Delete :0:BundleIsRelocatable", plist])
    flag = "true" if relocatable else "false"
    assert run(["/usr/libexec/PlistBuddy", "-c", f"Add :0:BundleIsRelocatable bool {flag}", plist]).returncode == 0
    cmd += ["--component-plist", plist]
    if scripts:
        cmd += ["--scripts", scripts]
    comp = work / "component.pkg"
    r = run([*cmd, comp])
    assert r.returncode == 0, r.stderr
    pkg = work / f"{name}.pkg"
    dist = work / "distribution.xml"
    dist.write_text(f"""<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
  <title>Drum Spike Plugin</title>
  <options customize="allow" require-scripts="false" hostArchitectures="{hostarchs}"/>
  <choices-outline><line choice="vst3"/></choices-outline>
  <choice id="vst3" title="VST3"><pkg-ref id="test.drumspike.ara.pkg"/></choice>
  <pkg-ref id="test.drumspike.ara.pkg" version="{pkgversion}">component.pkg</pkg-ref>
</installer-gui-script>
""")
    r = run(["productbuild", "--distribution", dist, "--package-path", work, pkg])
    assert r.returncode == 0, r.stderr
    return pkg


def check(pkg, *flags):
    r = run([CHECK, *flags, pkg])
    return r.returncode, r.stdout + r.stderr


@pytest.fixture(scope="module")
def good_bundle(tmp_path_factory):
    return make_bundle(tmp_path_factory.mktemp("good") / "DrumSpikeAra.vst3")


def clean_env(deps):
    """No DRUMSPIKE_ variable, and DS_ARA_DEPS on a folder of the test: no delivery bundle of this host."""
    env = {k: v for k, v in os.environ.items() if not k.startswith("DRUMSPIKE_")}
    env["DS_ARA_DEPS"] = str(deps)
    return env


def build(out, *args):
    r = subprocess.run([str(BUILD), *map(str, args), "--out", str(out)], cwd=ROOT, env=clean_env(out / "no-deps"),
                       capture_output=True, text=True, timeout=300)
    assert r.returncode == 0, r.stdout + r.stderr
    return r


@pytest.fixture(scope="module")
def built(tmp_path_factory, good_bundle):
    """The package made by build_plugin_pkg.sh itself (no signing variables: unsigned)."""
    out = tmp_path_factory.mktemp("built")
    r = build(out, "--bundle", good_bundle)
    return r, out / f"Drum-Spike-Plugin_{VERSION}.pkg"


def test_the_build_script_makes_an_unsigned_package_and_says_so(built):
    r, pkg = built
    assert pkg.is_file()
    assert "UNSIGNED package" in r.stdout and "unsigned:" in r.stdout
    assert not (pkg.parent / "stage").exists()


def test_the_unsigned_package_passes_with_unsigned_ok_and_names_what_it_skipped(built):
    rc, text = check(built[1], "--unsigned-ok")
    assert rc == 0, text
    assert "SKIPPED (--unsigned-ok)" in text and "do not ship" in text
    assert "PASS (unsigned-ok: the signature checks were skipped)" in text
    assert f"install location {LOCATION}" in text
    assert "lipo: DrumSpikeAra.vst3/Contents/MacOS/DrumSpikeAra is" in text
    assert "no install script" in text and "the bundle is not relocatable" in text


def test_strict_mode_fails_the_unsigned_package_on_the_signature(built):
    rc, text = check(built[1])
    assert rc == 1, text
    assert "FAIL: 2 signature: pkgutil --check-signature names no Developer ID Installer" in text
    assert "FAIL: 2 signature: spctl" in text and "FAIL: 2 signature: stapler" in text
    assert "SKIPPED" not in text


def test_the_package_is_not_installed_and_the_system_folders_are_untouched(built):
    # the check reads an expanded copy; it has no install step (the script text names none)
    for script in (CHECK, BUILD):
        text = script.read_text()
        assert "installer -pkg" not in text and "sudo" not in text
    rc, _ = check(built[1], "--unsigned-ok")
    assert rc == 0


def test_the_check_reports_the_sums_line(built, tmp_path):
    pkg = built[1]
    h = subprocess.run(["shasum", "-a", "256", str(pkg)], capture_output=True, text=True).stdout.split()[0]
    good = tmp_path / "SHA256SUMS"
    good.write_text(f"{h}  {pkg.name}\n")
    rc, text = check(pkg, "--unsigned-ok", "--sums", good)
    assert rc == 0 and "equals SHA256SUMS" in text, text
    bad = tmp_path / "BAD"
    bad.write_text(f"{'0' * 64}  {pkg.name}\n")
    rc, text = check(pkg, "--unsigned-ok", "--sums", bad)
    assert rc == 1 and "5 sums: sha256 is" in text, text
    none = tmp_path / "NONE"
    none.write_text(f"{h}  other.pkg\n")
    rc, text = check(pkg, "--unsigned-ok", "--sums", none)
    assert rc == 1 and "found nothing" in text, text


def test_a_package_that_is_no_package_fails(tmp_path):
    junk = tmp_path / "junk.pkg"
    junk.write_text("not a package")
    rc, text = check(junk, "--unsigned-ok")
    assert rc == 1 and "FAIL" in text


# ---- planted faults: each must FAIL the check (--unsigned-ok, so the cause is the fault)

def test_fault_an_extra_payload_file(tmp_path, good_bundle):
    pkg = make_pkg(tmp_path, "extra", good_bundle, extra=["README.txt"])
    rc, text = check(pkg, "--unsigned-ok")
    assert rc == 1 and "FAIL: 1 payload: top-level entries are:" in text and "README.txt" in text, text


def test_fault_a_wrong_install_location(tmp_path, good_bundle):
    pkg = make_pkg(tmp_path, "loc", good_bundle, location="/Applications")
    rc, text = check(pkg, "--unsigned-ok")
    assert rc == 1 and "FAIL: 1 payload: install location is '/Applications'" in text, text


def test_fault_a_version_mismatch_in_the_bundle(tmp_path):
    bundle = make_bundle(tmp_path / "old" / "DrumSpikeAra.vst3", version="0.1.0")
    pkg = make_pkg(tmp_path, "oldver", bundle)
    rc, text = check(pkg, "--unsigned-ok")
    assert rc == 1, text
    assert "FAIL: 4 version: DrumSpikeAra.vst3 CFBundleShortVersionString is 0.1.0" in text
    assert "FAIL: 4 version: DrumSpikeAra.vst3 DrumSpikeAra.clap CFBundleVersion is 0.1.0" in text


def test_fault_a_version_mismatch_in_the_package(tmp_path, good_bundle):
    pkg = make_pkg(tmp_path, "pkgver", good_bundle, pkgversion="0.1.0")
    rc, text = check(pkg, "--unsigned-ok")
    assert rc == 1 and "FAIL: 4 version: the package says 0.1.0" in text, text


def test_the_version_flag_names_the_app_version_away_from_the_repository(built):
    rc, text = check(built[1], "--unsigned-ok", "--version", "9.9.9")
    assert rc == 1 and "the app 9.9.9" in text, text
    rc, text = check(built[1], "--unsigned-ok", "--version", VERSION)
    assert rc == 0 and "(--version)" in text, text


def test_fault_a_thin_binary(tmp_path):
    bundle = make_bundle(tmp_path / "thin" / "DrumSpikeAra.vst3", archs=("arm64",))
    pkg = make_pkg(tmp_path, "thin", bundle)
    rc, text = check(pkg, "--unsigned-ok")
    assert rc == 1 and "FAIL: 3 bundle: lipo names 'arm64'" in text, text


def test_fault_a_bundle_changed_after_signing(tmp_path):
    bundle = make_bundle(tmp_path / "tamper" / "DrumSpikeAra.vst3")
    (bundle / "Contents/Resources").mkdir()
    (bundle / "Contents/Resources/late.txt").write_text("added after the signature\n")
    pkg = make_pkg(tmp_path, "tamper", bundle)
    rc, text = check(pkg, "--unsigned-ok")
    assert rc == 1 and "FAIL: 3 bundle: codesign --verify failed" in text, text


def test_fault_an_install_script(tmp_path, good_bundle):
    scripts = tmp_path / "scripts"
    scripts.mkdir()
    sc = scripts / "postinstall"
    sc.write_text("#!/bin/sh\nexit 0\n")
    sc.chmod(0o755)
    pkg = make_pkg(tmp_path, "script", good_bundle, scripts=scripts)
    rc, text = check(pkg, "--unsigned-ok")
    assert rc == 1 and "FAIL: 1 payload: the package carries install scripts" in text, text


def test_fault_a_relocatable_bundle(tmp_path, good_bundle):
    pkg = make_pkg(tmp_path, "reloc", good_bundle, relocatable=True)
    rc, text = check(pkg, "--unsigned-ok")
    assert rc == 1 and "FAIL: 1 payload: the bundle is relocatable" in text, text


# ---- the build script, dry run with names that are not real: the order of the signed path

def dry(*args, env_extra=FAKE_SIGN):
    env = clean_env(ROOT / "target/no-such-deps")
    env.update(env_extra)
    r = subprocess.run([str(BUILD), "--dry-run", *args], cwd=ROOT, env=env, capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stdout + r.stderr
    return r.stdout.splitlines()


def first(lines, *parts, after=-1):
    for i, line in enumerate(lines):
        if i > after and all(p in line for p in parts):
            return i
    raise AssertionError(f"no line with {parts} after line {after}:\n" + "\n".join(lines))


def test_dry_run_signs_inner_first_then_packages_signs_notarizes_staples_and_checks():
    lines = dry("--build")
    build = first(lines, "plugins/ara/check.sh", "'build'")
    clap = first(lines, "'codesign'", "'--options' 'runtime'", "'--timestamp'", "DrumSpikeAra.clap", after=build)
    vst3 = first(lines, "'codesign'", "'--options' 'runtime'", "'--timestamp'", "DrumSpikeAra.vst3'", after=clap)
    comp = first(lines, "'pkgbuild'", "'--install-location' '/Library/Audio/Plug-Ins/VST3'", "'--component-plist'", after=vst3)
    prod = first(lines, "'productbuild'", "'--sign' 'Developer ID Installer: Test Only (TEST000000)'", after=comp)
    sub = first(lines, "'notarytool' 'submit'", "Drum-Spike-Plugin_", "--keychain-profile", after=prod)
    assert not any("aaxplugin" in line for line in lines)
    st = first(lines, "'stapler' 'staple'", ".pkg", after=sub)
    val = first(lines, "'stapler' 'validate'", ".pkg", after=st)
    spc = first(lines, "'spctl' '-a' '-t' 'install'", after=val)
    first(lines, "check_plugin_pkg.sh", after=spc)
    assert lines[-1] == "DRY-RUN done. Nothing was built, signed or sent."


def test_dry_run_without_the_installer_identity_makes_an_unsigned_package():
    lines = dry(env_extra={k: v for k, v in FAKE_SIGN.items() if k != "DRUMSPIKE_INSTALLER_IDENTITY"})
    text = "\n".join(lines)
    assert "UNSIGNED package" in text and "'notarytool'" not in text and "'--sign'" not in text
    assert "codesign" not in text.replace("DRY-RUN", "")


def test_dry_run_with_three_bundles_never_signs_the_aax_bundle():
    lines = dry("--build", "--aax", "/nowhere/DrumSpikeAra.aaxplugin", "--arch", "arm64")
    au = first(lines, "'codesign'", "'--options' 'runtime'", "DrumSpikeAra.component'")
    assert not any("Drum Spike.app" in line and "'codesign'" in line for line in lines)
    comp = first(lines, "'pkgbuild'", f"'--install-location' '{AAX_LOCATION}'", after=au)
    first(lines, "'pkgbuild'", f"'--install-location' '{AU_LOCATION}'", after=au)
    first(lines, 'hostArchitectures="arm64"', after=comp)
    first(lines, "check_plugin_pkg.sh' '--arch' 'arm64'")
    assert not any("'codesign'" in line and "aaxplugin" in line for line in lines)


def test_an_unknown_architecture_is_a_usage_error():
    r = run([BUILD, "--dry-run", "--arch", "ppc"])
    assert r.returncode == 64 and "unknown plugin architectures" in r.stderr, r.stderr


def test_the_build_refuses_a_plugin_version_that_is_not_the_app_version(tmp_path):
    # a copy of the two scripts with a plugin manifest at another version
    fake = tmp_path / "repo"
    (fake / "tools/release").mkdir(parents=True)
    (fake / "apps/desktop/src-tauri").mkdir(parents=True)
    (fake / "plugins/ara").mkdir(parents=True)
    shutil.copy(BUILD, fake / "tools/release/build_plugin_pkg.sh")
    (fake / "apps/desktop/src-tauri/tauri.conf.json").write_text('{\n  "version": "0.9.35",\n  "name": "x"\n}\n')
    (fake / "plugins/ara/Cargo.toml").write_text('[package]\nname = "drumspike-ara"\nversion = "0.1.0"\n')
    r = subprocess.run([str(fake / "tools/release/build_plugin_pkg.sh"), "--dry-run"], capture_output=True, text=True)
    assert r.returncode == 1 and "is not the app version 0.9.35" in r.stderr, r.stderr


def test_the_plugin_version_is_the_app_version():
    text = (ROOT / "plugins/ara/Cargo.toml").read_text()
    crate = re.search(r'^\[package\][^\[]*?^version = "([^"]+)"', text, re.M | re.S).group(1)
    assert crate == VERSION


# ---- three components, the arm64 switch, the AAX bundle stays untouched

def hashes(bundle):
    return {str(f.relative_to(bundle)): hashlib.sha256(f.read_bytes()).hexdigest()
            for f in sorted(bundle.rglob("*")) if f.is_file()}


def three(tmp, archs):
    return (make_bundle(tmp / "v" / "DrumSpikeAra.vst3", archs=archs),
            make_bundle(tmp / "a" / "DrumSpikeAra.component", archs=archs),
            make_bundle(tmp / "x" / "DrumSpikeAra.aaxplugin", archs=archs, inner=False))


def expand(pkg, dest):
    assert run(["pkgutil", "--expand-full", pkg, dest]).returncode == 0
    return dest


@pytest.fixture(scope="module")
def built_three(tmp_path_factory):
    tmp = tmp_path_factory.mktemp("three")
    vst3, au, aax = three(tmp, ("arm64",))
    before = hashes(aax)
    build(tmp / "out", "--arch", "arm64", "--bundle", vst3, "--au", au, "--aax", aax)
    return tmp / "out" / f"Drum-Spike-Plugin_{VERSION}.pkg", aax, before


def test_three_components_pass_the_check_with_their_locations(built_three):
    rc, text = check(built_three[0], "--unsigned-ok", "--arch", "arm64")
    assert rc == 0, text
    for name, location in (("DrumSpikeAra.vst3", LOCATION), ("DrumSpikeAra.component", AU_LOCATION),
                           ("DrumSpikeAra.aaxplugin", AAX_LOCATION)):
        assert f"{name}: install location {location}" in text, text
        assert f"codesign --verify --deep --strict passes on {name}" in text
        assert f"package version {VERSION} ({name})" in text
    assert "3 choice(s) for 3 component(s)" in text and "hostArchitectures arm64" in text
    assert "found: DrumSpikeAra.aaxplugin signature (not demanded): flags=" in text


def test_the_aax_bundle_is_not_changed(built_three, tmp_path):
    pkg, aax, before = built_three
    assert before and hashes(aax) == before
    x = expand(pkg, tmp_path / "x")
    assert hashes(x / "aax.pkg/Payload/DrumSpikeAra.aaxplugin") == before
    assert not list(x.glob("*/Scripts"))


def test_a_universal_package_has_a_choice_only_for_a_bundle_that_is_in_it(built, tmp_path):
    dist = (expand(built[1], tmp_path / "x") / "Distribution").read_text()
    assert dist.count("<choice ") == 1 and 'hostArchitectures="arm64,x86_64"' in dist
    assert "<title>Drum Spike</title>" in dist and 'customize="always"' in dist


def test_the_au_of_the_delivery_folder_is_taken_when_it_is_there(tmp_path, good_bundle):
    make_bundle(tmp_path / "deps/delivery/DrumSpikeAra.component")
    r = subprocess.run([str(BUILD), "--bundle", str(good_bundle), "--out", str(tmp_path / "out")], cwd=ROOT,
                       env=clean_env(tmp_path / "deps"), capture_output=True, text=True, timeout=300)
    assert r.returncode == 0 and "choices: vst3 au" in r.stdout, r.stdout + r.stderr
    rc, text = check(tmp_path / "out" / f"Drum-Spike-Plugin_{VERSION}.pkg", "--unsigned-ok")
    assert rc == 0 and "2 choice(s) for 2 component(s)" in text, text


def test_universal_binaries_pass_the_arm64_check(tmp_path, good_bundle):
    build(tmp_path / "out", "--arch", "arm64", "--bundle", good_bundle)
    rc, text = check(tmp_path / "out" / f"Drum-Spike-Plugin_{VERSION}.pkg", "--unsigned-ok", "--arch", "arm64")
    assert rc == 0 and "is x86_64 arm64" in text, text


def test_fault_a_universal_product_definition_under_the_arm64_check(built):
    rc, text = check(built[1], "--unsigned-ok", "--arch", "arm64")
    assert rc == 1 and "hostArchitectures is 'arm64,x86_64' (want arm64)" in text, text


def test_fault_an_intel_only_binary_under_the_arm64_check(tmp_path):
    bundle = make_bundle(tmp_path / "intel" / "DrumSpikeAra.vst3", archs=("x86_64",))
    build(tmp_path / "out", "--arch", "arm64", "--bundle", bundle)
    rc, text = check(tmp_path / "out" / f"Drum-Spike-Plugin_{VERSION}.pkg", "--unsigned-ok", "--arch", "arm64")
    assert rc == 1 and "lipo names 'x86_64'" in text and "(want arm64)" in text, text


def test_fault_thin_au_and_aax_bundles_under_the_universal_check(built_three):
    rc, text = check(built_three[0], "--unsigned-ok")
    assert rc == 1, text
    for name in ("DrumSpikeAra.component", "DrumSpikeAra.aaxplugin"):
        assert f"lipo names 'arm64' for {name}/Contents/MacOS/DrumSpikeAra" in text


def test_fault_a_symlink_that_leaves_the_aax_bundle(tmp_path, good_bundle):
    aax = make_bundle(tmp_path / "x" / "DrumSpikeAra.aaxplugin", inner=False, sign=False)
    (aax / "Contents/Resources").mkdir()
    (aax / "Contents/Resources/inside").symlink_to("../Info.plist")
    (aax / "Contents/Resources/out").symlink_to("../../..")
    assert run(["codesign", "--force", "-s", "-", aax]).returncode == 0
    build(tmp_path / "out", "--bundle", good_bundle, "--aax", aax)
    rc, text = check(tmp_path / "out" / f"Drum-Spike-Plugin_{VERSION}.pkg", "--unsigned-ok")
    # only the line of this check: codesign's own message may name either link
    line = next((x for x in text.splitlines() if "symlink out of the bundle" in x), "")
    assert rc == 1 and "Resources/out -> ../../.." in line and "Resources/inside" not in line, text


def test_a_named_bundle_that_is_missing_stops_the_build(tmp_path, good_bundle):
    r = run([BUILD, "--bundle", good_bundle, "--aax", tmp_path / "none.aaxplugin", "--out", tmp_path],
            env=clean_env(tmp_path))
    assert r.returncode == 1 and "no bundle:" in r.stderr, r.stderr


# ---- the app component

def make_app(dest, version=VERSION, archs=("arm64",)):
    return make_bundle(dest / "Drum Spike.app", version=version, archs=archs, inner=False)


@pytest.fixture(scope="module")
def built_all(tmp_path_factory):
    tmp = tmp_path_factory.mktemp("all")
    vst3, au, aax = three(tmp, ("arm64",))
    app = make_app(tmp / "app")
    before = (hashes(app), hashes(aax))
    r = build(tmp / "out", "--arch", "arm64", "--app", app, "--bundle", vst3, "--au", au, "--aax", aax)
    return tmp / "out" / f"Drum-Spike_{VERSION}.pkg", app, aax, before, r


def test_the_one_installer_has_four_choices_and_passes_the_check(built_all, tmp_path):
    pkg = built_all[0]
    assert pkg.is_file() and "choices: app aax vst3 au" in built_all[4].stdout
    rc, text = check(pkg, "--unsigned-ok", "--arch", "arm64")
    assert rc == 0, text
    assert f"Drum Spike.app: install location {APP_LOCATION}" in text and "4 choice(s) for 4 component(s)" in text
    assert "codesign --verify --deep --strict passes on Drum Spike.app" in text
    assert f"Drum Spike.app CFBundleVersion {VERSION}" in text
    x = expand(pkg, tmp_path / "x")
    dist = (x / "Distribution").read_text()
    titles = ["Drum Spike app", "Plugin for Pro Tools (AAX)", "Plugin for VST3 hosts", "Plugin for Logic (AU)"]
    assert [t for t in re.findall(r'<choice [^>]*title="([^"]*)"', dist)] == titles
    assert "<title>Drum Spike</title>" in dist and 'customize="always"' in dist and 'hostArchitectures="arm64"' in dist
    assert "license" not in dist and "<script" not in dist and "com.cherryblossomvalley.drumspike.app.pkg" in dist
    readme = (x / "Resources/readme.txt").read_text()
    for path in (f"{APP_LOCATION}/Drum Spike.app", f"{AAX_LOCATION}/DrumSpikeAra.aaxplugin",
                 f"{LOCATION}/DrumSpikeAra.vst3", f"{AU_LOCATION}/DrumSpikeAra.component"):
        assert readme.count(path) == 2, path   # where it goes, and how to remove it
    assert "Apple silicon" in readme and "Each part works alone" in readme
    # the app replaces any installed version and never moves to a copy elsewhere
    info = (x / "app.pkg/PackageInfo").read_text()
    assert "<relocate>" not in info and re.search(r"<bundle-version\s*/>", info), info


def test_the_app_and_the_aax_bundle_are_not_changed_and_no_plugin_enters_the_app(built_all, tmp_path):
    pkg, app, aax, before, _ = built_all
    assert (hashes(app), hashes(aax)) == before
    x = expand(pkg, tmp_path / "x")
    assert hashes(x / "app.pkg/Payload/Drum Spike.app") == before[0]
    assert not [f for f in (x / "app.pkg/Payload").rglob("*")
                if f.suffix in (".vst3", ".component", ".aaxplugin", ".clap")]
    for comp in ("aax", "vst3", "au"):
        assert f'install-location="{APP_LOCATION}"' not in (x / f"{comp}.pkg/PackageInfo").read_text()


def test_a_package_with_only_the_app_passes(tmp_path):
    app = make_app(tmp_path / "app")
    r = build(tmp_path / "out", "--arch", "arm64", "--app", app)
    assert "no VST3 in the package" in r.stdout
    rc, text = check(tmp_path / "out" / f"Drum-Spike_{VERSION}.pkg", "--unsigned-ok", "--arch", "arm64")
    assert rc == 0 and "1 choice(s) for 1 component(s)" in text, text
    assert "DrumSpikeAra.vst3" not in text and "DrumSpikeAra.component" not in text


def test_a_package_with_only_plugins_passes_and_keeps_its_name(built):
    rc, text = check(built[1], "--unsigned-ok")
    assert rc == 0 and built[1].name.startswith("Drum-Spike-Plugin_") and "Drum Spike.app" not in text, text


def test_fault_an_app_of_another_version_or_thin_under_the_universal_check(tmp_path):
    app = make_app(tmp_path / "app", version="0.1.0")
    build(tmp_path / "out", "--app", app)
    rc, text = check(tmp_path / "out" / f"Drum-Spike_{VERSION}.pkg", "--unsigned-ok")
    assert rc == 1, text
    assert "Drum Spike.app CFBundleVersion is 0.1.0" in text and "(want arm64 and x86_64)" in text


def test_strict_mode_asks_the_app_for_a_developer_id_and_a_ticket(built_all):
    rc, text = check(built_all[0], "--arch", "arm64")
    assert rc == 1, text
    assert "FAIL: 2 signature: Drum Spike.app is not signed with a Developer ID Application" in text
    assert "FAIL: 2 signature: stapler validate failed" in text and "on Drum Spike.app" in text
