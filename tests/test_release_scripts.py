"""X-5 (P3-9b), #1021: release.sh notarizes and staples the .app before the installer is made; a release
ships one installer (app and plugin choices) and SHA256SUMS, no disk image. Agents run only --dry-run: the
names below are not real (no keychain item, no notary profile, no gh command runs)."""
import os
import plistlib
import re
import shutil
import subprocess
import sys

import pytest

from helpers import ROOT

pytestmark = pytest.mark.skipif(sys.platform != "darwin", reason="the release scripts run on macOS only")

RELEASE = ROOT / "apps/desktop/scripts/release.sh"
BUILD_DMG = ROOT / "apps/desktop/scripts/build-dmg.sh"
FAKE = {"DRUMSPIKE_SIGN_IDENTITY": "Developer ID Application: Test Only (TEST000000)",
        "DRUMSPIKE_INSTALLER_IDENTITY": "Developer ID Installer: Test Only (TEST000000)",
        "DRUMSPIKE_NOTARY_PROFILE": "test-only-profile",
        "DRUMSPIKE_INSTALLER_PARTS": "app vst3 au"}
VERSION = re.search(r'"version":\s*"([^"]+)"', (ROOT / "apps/desktop/src-tauri/tauri.conf.json").read_text()).group(1)
CHECK_DRAFT = ROOT / "tools/release/check_release_draft.sh"


def clean_env(extra=None, signed=True):
    env = {k: v for k, v in os.environ.items() if not k.startswith("DRUMSPIKE_")}
    if signed:
        env.update(FAKE)
    env.update(extra or {})
    return env


ARCHS_FILE = ROOT / "apps/desktop/scripts/release-archs"
BOTH = "arm64 x86_64"


def release(*args, archs=None, signed=True, extra=None):
    env = clean_env(extra, signed)
    if archs is not None:
        env["DRUMSPIKE_RELEASE_ARCHS"] = archs
    return subprocess.run([str(RELEASE), *args], cwd=ROOT, env=env, capture_output=True, text=True, timeout=60)


def dry_run(*args, archs="arm64", extra=None, signed=True):
    r = release("--dry-run", *args, archs=archs, extra=extra, signed=signed)
    assert r.returncode == 0, r.stdout + r.stderr
    return r.stdout.splitlines()


def first(lines, *parts, after=-1):
    """The index of the first line after `after` that holds every part, else a failure with the lines."""
    for i, line in enumerate(lines):
        if i > after and all(p in line for p in parts):
            return i
    raise AssertionError(f"no line with {parts} after line {after}:\n" + "\n".join(lines))


@pytest.mark.parametrize("arch,triple", [("arm64", "aarch64-apple-darwin"), ("x86_64", "x86_64-apple-darwin")])
def test_the_app_is_notarized_and_stapled_before_anything_else(arch, triple):
    lines = dry_run("--arch", arch, archs=BOTH)
    app = f"target/{triple}/release/bundle/macos/Drum Spike.app"
    build_app = first(lines, "DRY-RUN would run:", "build-dmg.sh", "'--arch' '%s'" % arch, "'--app-only'")
    submit_app = first(lines, "DRY-RUN would run:", "'notarytool' 'submit'", "Drum Spike.app.zip", after=build_app)
    staple_app = first(lines, "DRY-RUN would run:", "'stapler' 'staple'", app, after=submit_app)
    validate_app = first(lines, "DRY-RUN would run:", "'stapler' 'validate'", app, after=staple_app)
    assert not any("check.sh" in x or "pkgbuild" in x for x in lines[:validate_app])
    if arch == "x86_64":
        assert "== installer: none for x86_64 (#1021); only the Intel .app was built" in lines


def test_the_release_path_makes_the_installer_and_no_disk_image():
    lines = dry_run()
    app = "target/aarch64-apple-darwin/release/bundle/macos/Drum Spike.app"
    ready = first(lines, "'stapler' 'validate'", app)
    plugins = first(lines, "DRY-RUN would run:", "plugins/ara/check.sh", "'build'", after=ready)
    product = first(lines, "'productbuild'", f"Drum-Spike_{VERSION}.pkg", after=plugins)
    submit = first(lines, "'notarytool' 'submit'", f"Drum-Spike_{VERSION}.pkg", after=product)
    first(lines, "check_plugin_pkg.sh", "'--arch' 'arm64'", after=submit)
    assert not any("DrumSpikeAra.aaxplugin" in x for x in lines)
    assert lines[-1] == "DRY-RUN done. Nothing was built, signed or sent."
    for run in (lines, dry_run("--publish-only", "--draft"), dry_run("--publish")):
        commands = [x for x in run if x.startswith("DRY-RUN would")]
        assert commands and not any(".dmg" in x or "'--dmg-only'" in x or "hdiutil" in x for x in commands), commands


def test_the_release_has_the_installer_and_the_sums_only():
    lines = dry_run("--publish-only", "--draft")
    create = first(lines, "'gh' 'release' 'create'", f"Drum-Spike_{VERSION}.pkg", "SHA256SUMS")
    assert ".dmg" not in lines[create]
    first(lines, "DRY-RUN would check the draft:", "check_plugin_pkg.sh", "--sums", after=create)
    text = "\n".join(x for x in lines if x.startswith("  | "))
    notes = text.split("## What changed")[0]   # below it: commit subjects, free text
    assert f"Drum-Spike_{VERSION}.pkg" in notes and ".dmg" not in notes, notes
    for title in ("Drum Spike app", "Plugin for VST3 hosts", "Plugin for Logic (AU)"):
        assert f"  |   - {title}" in lines, lines
    assert "  |   - Plugin for Pro Tools (AAX)" not in lines


def test_app_only_installer_builds_no_plugin():
    extra = {"DRUMSPIKE_INSTALLER_PARTS": "app"}
    lines = dry_run(extra=extra)
    assert not any("check.sh" in x for x in lines)
    assert not any(x.startswith("DRY-RUN would run: 'pkgbuild'") and "DrumSpikeAra" in x for x in lines), lines
    first(lines, "'productbuild'", f"Drum-Spike_{VERSION}.pkg")
    lines = dry_run("--publish-only", "--draft", extra=extra)
    assert "  |   - Drum Spike app" in lines and not any("Plugin for" in x for x in lines), lines


@pytest.mark.parametrize("value,reason", [("vst3", "app must be listed"), ("app vst2", "unknown part 'vst2'")])
def test_a_bad_parts_list_stops_before_any_step(value, reason):
    r = release("--dry-run", archs="arm64", extra={"DRUMSPIKE_INSTALLER_PARTS": value})
    assert r.returncode == 64 and reason in r.stderr and r.stdout == "", r.stdout + r.stderr


def test_the_signed_path_needs_the_installer_identity():
    for args in (("--dry-run",), ("--dry-run", "--publish-only", "--draft")):
        r = release(*args, archs="arm64", extra={"DRUMSPIKE_INSTALLER_IDENTITY": ""})
        assert r.returncode == 1 and "DRUMSPIKE_INSTALLER_IDENTITY is not set" in r.stderr, r.stdout + r.stderr
        assert "DRY-RUN would run" not in r.stdout


def test_a_part_that_cannot_be_made_is_named_with_the_rerun_value():
    r = release("--dry-run", archs="arm64", extra={"DRUMSPIKE_INSTALLER_PARTS": ""})   # the default: all four
    assert r.returncode == 1 and "installer part 'aax' failed" in r.stderr, r.stderr
    assert "DRUMSPIKE_INSTALLER_PARTS='app vst3 au'" in r.stderr
    assert "'productbuild'" not in r.stdout and "'notarytool' 'submit' " in r.stdout   # the app was done first


def aax_bundle(folder, version):
    bundle = folder / "DrumSpikeAra.aaxplugin"
    (bundle / "Contents").mkdir(parents=True)
    (bundle / "Contents/Info.plist").write_bytes(
        plistlib.dumps({"CFBundleShortVersionString": version, "CFBundleVersion": version}))
    return bundle


def test_an_aax_bundle_of_another_version_fails_the_aax_part(tmp_path):
    extra = {"DRUMSPIKE_INSTALLER_PARTS": "app aax", "DRUMSPIKE_AAX_BUNDLE": str(aax_bundle(tmp_path, "0.0.1"))}
    r = release("--dry-run", archs="arm64", extra=extra)
    assert r.returncode == 1 and "installer part 'aax' failed" in r.stderr, r.stdout + r.stderr
    assert f"is '0.0.1', the release is {VERSION}" in r.stderr and "DRUMSPIKE_INSTALLER_PARTS='app'" in r.stderr


def test_an_aax_bundle_at_the_release_version_goes_into_the_installer(tmp_path):
    bundle = aax_bundle(tmp_path, VERSION)
    extra = {"DRUMSPIKE_INSTALLER_PARTS": "app aax", "DRUMSPIKE_AAX_BUNDLE": str(bundle)}
    lines = dry_run(extra=extra)
    first(lines, "'ditto'", str(bundle), "DrumSpikeAra.aaxplugin")
    assert not any("'--force'" in x and "aaxplugin" in x for x in lines), lines
    # a command instead of a path: it is printed, never run, by a dry run
    lines = dry_run(extra={"DRUMSPIKE_INSTALLER_PARTS": "app aax", "DRUMSPIKE_AAX_COMMAND": "/nowhere/make-aax"})
    first(lines, "DRY-RUN would run: '/nowhere/make-aax'")


def test_there_is_no_intel_installer():
    for args in (("--dry-run",), ("--dry-run", "--publish-only", "--draft"), ("--dry-run", "--arch", "arm64", "--publish")):
        r = release(*args, archs=BOTH)
        assert r.returncode == 64 and "no Intel installer" in r.stderr, r.stdout + r.stderr


def test_the_release_notes_name_no_model_licence():
    text = RELEASE.read_text(encoding="utf-8")
    assert "Drum Spike is free and open source (Apache-2.0)." in text
    lowered = text.lower()
    # the forbidden licence names, split so this checker file carries no model name itself
    for term in ("ad" + "tof", "cc by-nc-sa", "non-commercial", "on" + "nx"):
        assert term not in lowered, term


def test_build_dmg_knows_the_phases_and_the_dmg_phase_needs_the_app(tmp_path):
    r = subprocess.run([str(BUILD_DMG), "--bogus"], cwd=ROOT, capture_output=True, text=True, timeout=60)
    assert r.returncode == 64 and "--app-only" in r.stderr and "--dmg-only" in r.stderr, r.stderr
    env = dict(os.environ, DRUMSPIKE_BUNDLE_DIR=str(tmp_path))
    r = subprocess.run([str(BUILD_DMG), "--arch", "x86_64", "--dmg-only"], cwd=ROOT, env=env,
                       capture_output=True, text=True, timeout=120)
    assert r.returncode == 1 and "no app at" in r.stderr, r.stdout + r.stderr
    assert "release build" not in r.stdout and "ON" + "NX Runtime" not in r.stdout   # the dmg phase builds nothing


# ---- #881: the architectures of a release (release-archs, DRUMSPIKE_RELEASE_ARCHS)

def test_the_tracked_switch_is_one_line_with_a_valid_list():
    text = ARCHS_FILE.read_text(encoding="utf-8")
    assert text in ("arm64\n", "arm64 x86_64\n"), text
    r = release("--print-archs")
    assert r.returncode == 0 and r.stdout == text, r.stdout + r.stderr


@pytest.mark.parametrize("value,listed", [("arm64", "arm64"), (BOTH, BOTH), ("x86_64  arm64", BOTH)])
def test_the_variable_overrides_the_file(value, listed):
    r = release("--print-archs", archs=value)
    assert r.returncode == 0 and r.stdout == listed + "\n", r.stdout + r.stderr


@pytest.mark.parametrize("value,reason", [("", "arm64 must be listed"), ("  ", "arm64 must be listed"),
                                          ("x86_64", "arm64 must be listed"),
                                          ("arm64 ppc", "unknown value 'ppc'"), ("arm64,x86_64", "unknown value"),
                                          ("arm64 *", "unknown value '*'")])
def test_a_bad_list_stops_before_any_step(value, reason):
    for args in (("--print-archs",), ("--dry-run",), ("--dry-run", "--publish-only", "--draft")):  # any mode
        r = release(*args, archs=value)
        assert r.returncode == 64 and reason in r.stderr and r.stdout == "", r.stdout + r.stderr


@pytest.mark.parametrize("args,signed", [((), True), ((), False), (("--publish-only", "--draft"), True),
                                         (("--publish", "--replace"), True)])
def test_an_apple_silicon_only_release_has_no_intel_step_or_file(args, signed):
    r = release("--dry-run", *args, archs="arm64", signed=signed)
    assert r.returncode == 0, r.stdout + r.stderr
    for intel in ("x86_64", "x86-mac", "Intel"):
        # the commit subjects in the generated notes are free text, not part of the release
        out = "\n".join(x for x in r.stdout.splitlines() if not x.startswith("  | - "))
        assert intel not in out, out
    assert "aarch64" in r.stdout or "'--arch' 'arm64'" in r.stdout, r.stdout
    if args:
        lines = r.stdout.splitlines()
        first(lines, "'gh' 'release' 'create'", ".pkg", "SHA256SUMS")


def test_an_unlisted_architecture_is_refused():
    r = release("--dry-run", "--arch", "x86_64", archs="arm64")
    assert r.returncode == 64 and "x86_64 is not a release architecture" in r.stderr and r.stdout == "", r.stdout + r.stderr


def workflow_job(name):
    """The text of one job of release.yml (the test environment has no YAML parser)."""
    text = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
    m = re.search(rf"^  {name}:\n((?:    .*\n?|\s*\n|  #.*\n)*)", text.split("\njobs:\n", 1)[1], re.M)
    assert m, name
    return m.group(1)


def workflow_steps(job):
    return [s for s in re.split(r"^      - ", workflow_job(job), flags=re.M)[1:]]


def run_script(job, step_name):
    step, = [s for s in workflow_steps(job) if s.startswith(f"name: {step_name}\n")]
    body = step.split("        run: |\n", 1)[1]
    lines = []
    for line in body.splitlines():
        if line.strip() and not line.startswith("          "):
            break
        lines.append(line[10:])
    return "\n".join(lines)


def test_the_workflow_writes_the_sums_of_the_installer(tmp_path):
    """The shell of the two steps of release.yml that name the installer, run on a stand-in file."""
    folder = tmp_path / "target/installer"
    folder.mkdir(parents=True)
    (folder / "Drum-Spike_1.2.3.pkg").write_bytes(b"pkg")
    output = tmp_path / "out"
    env = dict(os.environ, V="1.2.3", GITHUB_OUTPUT=str(output))
    for job, name in (("build", "Check file names, write SHA256SUMS"),
                      ("publish", "Same files as the build and the Intel check")):
        r = subprocess.run(["bash", "-e", "-c", run_script(job, name)], cwd=tmp_path, env=env,
                           capture_output=True, text=True, timeout=60)
        assert r.returncode == 0, r.stdout + r.stderr
    sums = (tmp_path / "target/release-1.2.3/SHA256SUMS").read_text().splitlines()
    assert [x.split("  ", 1)[1] for x in sums] == ["Drum-Spike_1.2.3.pkg"]
    assert output.read_text() == "intel_dmg=false\n"


def test_the_workflow_uploads_the_installer_and_passes_repository_variables():
    text = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
    for name in ("DRUMSPIKE_INSTALLER_IDENTITY", "DRUMSPIKE_INSTALLER_PARTS", "DRUMSPIKE_AAX_BUNDLE",
                 "DRUMSPIKE_AAX_COMMAND", "DS_ARA_DEPS"):
        assert f"  {name}: ${{{{ vars.{name} }}}}\n" in text, name
    assert "secrets." not in text
    upload, = [s for s in workflow_steps("build") if s.startswith("name: Upload installer\n")]
    assert "path: target/installer/Drum-Spike_${{ needs.check.outputs.version }}.pkg\n" in upload
    assert "dmg-arm64" not in text


def test_the_workflow_gates_every_intel_part_on_the_switch():
    listed = "contains(needs.check.outputs.archs, 'x86_64')"
    assert "archs: ${{ steps.archs.outputs.archs }}" in workflow_job("check")
    assert "\n    if: needs.build.outputs.intel_dmg == 'true'\n" in "\n" + workflow_job("intel-check")
    intel_artifacts = [s for job in ("build", "publish") for s in workflow_steps(job)
                       if "-artifact@" in s and "name: dmg-x86_64" in s]
    assert len(intel_artifacts) == 2
    assert all(f"        if: {listed}\n" in s for s in intel_artifacts), intel_artifacts
    publish = " ".join(workflow_job("publish").split("    needs:", 1)[0].split())
    for part in ("!cancelled()", "!inputs.dry_run", "needs.check.result == 'success'", "needs.build.result == 'success'",
                 "needs.intel-check.result == 'success'",
                 "needs.intel-check.result == 'skipped' && !" + listed):
        assert part in publish, publish


# ---- #1021: the check of a draft release (a fake gh, a stub package check and a stub check_private)

def draft_repo(tmp_path, assets, body, draft="true", report="ok:   Drum Spike.app: install location /Applications"):
    root = tmp_path / "repo"
    (root / "tools/release").mkdir(parents=True)
    shutil.copy(CHECK_DRAFT, root / "tools/release/check_release_draft.sh")
    stub = root / "tools/release/check_plugin_pkg.sh"
    stub.write_text(f"#!/bin/sh\necho \"args: $*\"\necho '{report}'\n")
    stub.chmod(0o755)
    files = tmp_path / "files"
    files.mkdir()
    for name, content in assets.items():
        (files / name).write_text(content)
    (tmp_path / "body").write_text(body)
    binary = tmp_path / "bin"
    binary.mkdir()
    gh = binary / "gh"
    gh.write_text(f"""#!/bin/sh
case "$*" in
  *isDraft*) echo {draft} ;;
  *"--json assets"*) ls '{files}' ;;
  *"release download"*) while [ "$1" != --dir ]; do shift; done; cp '{files}'/* "$2" ;;
  *"--json body"*) cat '{tmp_path}/body' ;;
  *) exit 1 ;;
esac
""")
    uv = binary / "uv"
    uv.write_text("#!/bin/sh\nexit 0\n")
    for tool in (gh, uv):
        tool.chmod(0o755)
    env = dict(os.environ, PATH=f"{binary}:{os.environ['PATH']}")
    return subprocess.run([str(root / "tools/release/check_release_draft.sh"), "v1.2.3"], env=env,
                          capture_output=True, text=True, timeout=60)


GOOD = {"Drum-Spike_1.2.3.pkg": "pkg", "SHA256SUMS": "abc  Drum-Spike_1.2.3.pkg\n"}
BODY = "Drum Spike 1.2.3 for macOS.\n- `Drum-Spike_1.2.3.pkg`: the installer\n"


def test_a_good_draft_passes_and_the_package_check_is_strict(tmp_path):
    r = draft_repo(tmp_path, GOOD, BODY)
    assert r.returncode == 0 and r.stdout.splitlines()[-1] == "PASS", r.stdout + r.stderr
    assert "args: --arch arm64 --version 1.2.3 --sums" in r.stdout and "--unsigned-ok" not in r.stdout


@pytest.mark.parametrize("change,reason", [
    ({"assets": {**GOOD, "Drum-Spike_1.2.3_aarch64.dmg": "x"}}, "assets are"),
    ({"body": "Drum Spike 1.2.3 for macOS.\n"}, "does not name Drum-Spike_1.2.3.pkg"),
    ({"draft": "false"}, "is not a draft"),
    ({"report": "ok:   DrumSpikeAra.vst3: install location x"}, "does not hold Drum Spike.app"),
])
def test_a_wrong_draft_fails(tmp_path, change, reason):
    r = draft_repo(tmp_path, change.pop("assets", GOOD), change.pop("body", BODY), **change)
    assert r.returncode == 1 and reason in r.stdout, r.stdout + r.stderr
    assert r.stdout.splitlines()[-1].startswith("FAIL"), r.stdout
