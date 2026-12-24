"""X-5 (P3-9b): release.sh notarizes and staples the .app before the .dmg is made, then notarizes and
staples the .dmg, for each architecture. Agents run only --dry-run: the names below are not real (no
keychain item, no notary profile, no gh command runs). build-dmg.sh has the phases --app-only and
--dmg-only for this order."""
import os
import re
import subprocess
import sys

import pytest

from helpers import ROOT

pytestmark = pytest.mark.skipif(sys.platform != "darwin", reason="the release scripts run on macOS only")

RELEASE = ROOT / "apps/desktop/scripts/release.sh"
BUILD_DMG = ROOT / "apps/desktop/scripts/build-dmg.sh"
FAKE = {"DRUMSPIKE_SIGN_IDENTITY": "Developer ID Application: Test Only (TEST000000)",
        "DRUMSPIKE_NOTARY_PROFILE": "test-only-profile"}


ARCHS_FILE = ROOT / "apps/desktop/scripts/release-archs"
BOTH = "arm64 x86_64"


def dry_run(*args, bundle=None, archs=BOTH):
    env = dict(os.environ, **FAKE)
    env.pop("DRUMSPIKE_BUNDLE_DIR", None)
    env["DRUMSPIKE_RELEASE_ARCHS"] = archs
    if bundle:
        env["DRUMSPIKE_BUNDLE_DIR"] = str(bundle)
    r = subprocess.run([str(RELEASE), "--dry-run", *args], cwd=ROOT, env=env, capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stdout + r.stderr
    return r.stdout.splitlines()


def first(lines, *parts, after=-1):
    """The index of the first line after `after` that holds every part, else a failure with the lines."""
    for i, line in enumerate(lines):
        if i > after and all(p in line for p in parts):
            return i
    raise AssertionError(f"no line with {parts} after line {after}:\n" + "\n".join(lines))


@pytest.mark.parametrize("arch,triple,suffix", [("arm64", "aarch64-apple-darwin", "aarch64"),
                                                ("x86_64", "x86_64-apple-darwin", "x86_64")])
def test_the_app_is_notarized_and_stapled_before_the_dmg_is_made(arch, triple, suffix):
    lines = dry_run("--arch", arch)
    app = f"target/{triple}/release/bundle/macos/Drum Spike.app"
    dmg = f"target/{triple}/release/bundle/dmg/Drum Spike_"
    build_app = first(lines, "DRY-RUN would run:", "build-dmg.sh", "'--arch' '%s'" % arch, "'--app-only'")
    submit_app = first(lines, "DRY-RUN would run:", "'notarytool' 'submit'", "Drum Spike.app.zip", after=build_app)
    staple_app = first(lines, "DRY-RUN would run:", "'stapler' 'staple'", app, after=submit_app)
    validate_app = first(lines, "DRY-RUN would run:", "'stapler' 'validate'", app, after=staple_app)
    make_dmg = first(lines, "DRY-RUN would run:", "build-dmg.sh", "'--arch' '%s'" % arch, "'--dmg-only'", after=validate_app)
    submit_dmg = first(lines, "DRY-RUN would run:", "'notarytool' 'submit'", dmg, f"_{suffix}.dmg", after=make_dmg)
    staple_dmg = first(lines, "DRY-RUN would run:", "'stapler' 'staple'", f"_{suffix}.dmg", after=submit_dmg)
    first(lines, "DRY-RUN would run:", "'stapler' 'validate'", f"_{suffix}.dmg", after=staple_dmg)
    # the app inside the stapled .dmg has its own ticket (checked on a read-only mount)
    first(lines, "DRY-RUN would check", "inside the .dmg", "stapler validate", after=staple_dmg)
    # no .dmg is made before the app has its ticket, and no step builds the whole thing at once
    assert not any("build-dmg.sh" in x and "--app-only" not in x and "--dmg-only" not in x for x in lines), lines
    assert not any("'stapler' 'staple'" in x and ".dmg" in x for x in lines[:make_dmg])


def test_both_architectures_follow_the_order_and_nothing_runs():
    lines = dry_run()
    for triple in ("aarch64-apple-darwin", "x86_64-apple-darwin"):
        app = f"target/{triple}/release/bundle/macos/Drum Spike.app"
        staple_app = first(lines, "'stapler' 'staple'", app)
        first(lines, "build-dmg.sh", "'--dmg-only'", after=staple_app)
    assert lines[-1] == "DRY-RUN done. Nothing was built, signed or sent."
    assert not any(x.startswith("== ") and "signed and notarized" in x for x in lines)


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


# ---- #511: the plugin installer package in the release

INSTALLER = {"DRUMSPIKE_INSTALLER_IDENTITY": "Developer ID Installer: Test Only (TEST000000)"}


def dry_run_env(*args, extra=None):
    env = {k: v for k, v in os.environ.items() if not k.startswith("DRUMSPIKE_")}
    env.update(FAKE)
    env["DRUMSPIKE_RELEASE_ARCHS"] = BOTH
    env.update(extra or {})
    r = subprocess.run([str(RELEASE), "--dry-run", *args], cwd=ROOT, env=env, capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stdout + r.stderr
    return r.stdout.splitlines()


def test_the_plugin_package_is_built_after_the_app_files_and_listed_in_the_sums():
    lines = dry_run_env("--publish-only", "--draft", extra=INSTALLER)
    assert any("Drum-Spike-Plugin_" in x and x.rstrip().endswith(".pkg") and x.startswith("  ") for x in lines), lines
    first(lines, "DRY-RUN plugin package:", "would be checked and included")
    create = first(lines, "'gh' 'release' 'create'", "Drum-Spike-Plugin_", ".pkg", "SHA256SUMS")
    first(lines, "DRY-RUN would check the draft:", "check_plugin_pkg.sh", "--sums", after=create)
    # the build run: the package comes after the notarized .dmg of the last architecture
    lines = dry_run_env(extra=INSTALLER)
    last_dmg = max(i for i, x in enumerate(lines) if "'stapler' 'validate'" in x and ".dmg" in x)
    pkg = first(lines, "== plugin package (after the app files", after=last_dmg)
    first(lines, "'notarytool' 'submit'", "Drum-Spike-Plugin_", after=pkg)


def test_one_switch_turns_the_plugin_package_off():
    for value in ("off", "0"):
        lines = dry_run_env("--publish-only", "--draft", extra={**INSTALLER, "DRUMSPIKE_PLUGIN_PKG": value})
        text = "\n".join(lines)
        assert "plugin package: off" in text and ".pkg" not in text, text
    lines = dry_run_env(extra={**INSTALLER, "DRUMSPIKE_PLUGIN_PKG": "off"})
    assert "== plugin package: off (DRUMSPIKE_PLUGIN_PKG=off); the release has the app files only" in lines
    assert not any("pkgbuild" in x or "Drum-Spike-Plugin" in x for x in lines)
    assert lines[-1] == "DRY-RUN done. Nothing was built, signed or sent."


def test_without_the_installer_identity_the_plugin_step_is_skipped_and_the_app_release_is_whole():
    lines = dry_run_env("--publish-only", "--draft")
    text = "\n".join(lines)
    assert ".pkg" not in text
    first(lines, "'gh' 'release' 'create'", "Drum-Spike_", "_aarch64.dmg", "_x86_64.dmg", "SHA256SUMS")
    lines = dry_run_env()
    assert any("plugin package: skipped (DRUMSPIKE_INSTALLER_IDENTITY is not set)" in x for x in lines)


def test_a_plugin_failure_is_a_warning_and_never_stops_the_release():
    text = RELEASE.read_text(encoding="utf-8")
    # the child runs in its own shell, in an if: its failure cannot reach set -e of release.sh
    assert 'elif ! "$pkg_tool" --build --out "$pkg_dir"; then' in text
    assert "WARNING: the plugin package failed; the release goes on with the app files only" in text
    assert "WARNING: the plugin package fails its check: it is NOT in this release" in text
    assert "WARNING: the plugin package of the draft FAILS its check" in text
    # the app files are built and checked in the loop BEFORE the plugin step
    assert text.index('"$builder" --arch "$a" --dmg-only') < text.index("== plugin package (after the app files")


# ---- #881: the architectures of a release (release-archs, DRUMSPIKE_RELEASE_ARCHS)

def release(*args, archs=None, signed=True):
    env = {k: v for k, v in os.environ.items() if not k.startswith("DRUMSPIKE_")}
    if signed:
        env.update(FAKE)
    if archs is not None:
        env["DRUMSPIKE_RELEASE_ARCHS"] = archs
    return subprocess.run([str(RELEASE), *args], cwd=ROOT, env=env, capture_output=True, text=True, timeout=60)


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
    for args in (("--print-archs",), ("--dry-run",), ("--dry-run", "--publish-only", "--draft")):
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
        first(lines, "'gh' 'release' 'create'", "_aarch64.dmg", "SHA256SUMS")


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


@pytest.mark.parametrize("archs", ["arm64", BOTH])
def test_the_workflow_touches_the_intel_files_only_when_listed(archs, tmp_path):
    """The shell of the two steps of release.yml that name the .dmg files, run on stand-in files."""
    suffixes = ["aarch64", "x86_64"] if archs == BOTH else ["aarch64"]
    for suffix in suffixes:
        folder = tmp_path / "target" / f"{suffix}-apple-darwin" / "release/bundle/dmg"
        folder.mkdir(parents=True)
        (folder / f"Drum Spike_1.2.3_{suffix}.dmg").write_bytes(suffix.encode())
    env = dict(os.environ, V="1.2.3", ARCHS=archs)
    for job, name in (("build", "Check file names, write SHA256SUMS"),
                      ("publish", "Same files as the build and the Intel check")):
        r = subprocess.run(["bash", "-e", "-c", run_script(job, name)], cwd=tmp_path, env=env,
                           capture_output=True, text=True, timeout=60)
        assert r.returncode == 0, r.stdout + r.stderr
    sums = (tmp_path / "target/release-1.2.3/SHA256SUMS").read_text().splitlines()
    assert [x.split("  ", 1)[1] for x in sums] == [f"Drum Spike_1.2.3_{s}.dmg" for s in suffixes]


def test_the_workflow_gates_every_intel_part_on_the_switch():
    listed = "contains(needs.check.outputs.archs, 'x86_64')"
    assert "archs: ${{ steps.archs.outputs.archs }}" in workflow_job("check")
    assert f"\n    if: {listed}\n" in "\n" + workflow_job("intel-check")
    intel_artifacts = [s for job in ("build", "publish") for s in workflow_steps(job)
                       if "-artifact@" in s and "name: dmg-x86_64" in s]
    assert len(intel_artifacts) == 2
    assert all(f"        if: {listed}\n" in s for s in intel_artifacts), intel_artifacts
    publish = " ".join(workflow_job("publish").split("    needs:", 1)[0].split())
    for part in ("!cancelled()", "!inputs.dry_run", "needs.check.result == 'success'", "needs.build.result == 'success'",
                 "needs.intel-check.result == 'success'",
                 "needs.intel-check.result == 'skipped' && !" + listed):
        assert part in publish, publish
