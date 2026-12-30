"""Tests for the vendor-material guard (tools/check_vendor_leak.py). The "vendor package"
of these tests is invented text in a temp folder, never a real package."""
import os
import subprocess
import sys
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1] / "tools"
REPO = Path(__file__).resolve().parents[1]

SECRET = "    virtual FloobResult BindZumquuxController(const FloobHost* inHost, uint32_t inRoles) = 0;"
SHARED = "static const double kFloobPublicConstantSharedWithOpenSource = 44100.0;"
SHORT = "return 0;"


def run(argv, env_extra, cwd=REPO):
    env = {k: v for k, v in os.environ.items() if not k.startswith("DRUMSPIKE_VENDOR_")}
    env.update(env_extra)
    return subprocess.run([sys.executable, str(TOOLS / "check_vendor_leak.py"), *argv],
                          capture_output=True, text=True, env=env, cwd=cwd)


def vendor(tmp_path):
    v = tmp_path / "vendor" / "Interfaces"
    v.mkdir(parents=True)
    (v / "Floob.h").write_text(f"// header\n{SECRET}\n{SHARED}\n{SHORT}\n}}\n", encoding="utf-8")
    return tmp_path / "vendor"


def test_a_copied_line_is_found_and_the_vendor_text_is_not_printed(tmp_path):
    v = vendor(tmp_path)
    f = tmp_path / "glue.cpp"
    f.write_text(f"int x;\n{SECRET}\n", encoding="utf-8")
    r = run([str(f)], {"DRUMSPIKE_VENDOR_PRIVATE_DIRS": str(v)})
    assert r.returncode == 1, r.stderr
    assert "glue.cpp:2" in r.stderr
    assert "BindZumquuxController" not in r.stderr + r.stdout


def test_other_indent_and_spacing_do_not_hide_a_copy(tmp_path):
    v = vendor(tmp_path)
    f = tmp_path / "body.md"
    f.write_text(SECRET.strip().replace(", ", ",   ").replace(" = ", "=") + "\n", encoding="utf-8")
    r = run(["--text-file", str(f)], {"DRUMSPIKE_VENDOR_PRIVATE_DIRS": str(v)})
    assert r.returncode == 1, r.stderr
    assert "body.md:1" in r.stderr


def test_clean_text_and_short_lines_pass(tmp_path):
    v = vendor(tmp_path)
    f = tmp_path / "own.cpp"
    f.write_text(f"int own_code_of_this_project_with_a_long_line = 1;\n{SHORT}\n}}\n", encoding="utf-8")
    r = run([str(f)], {"DRUMSPIKE_VENDOR_PRIVATE_DIRS": str(v)})
    assert r.returncode == 0, r.stderr
    assert "vendor lines compared" in r.stdout


def test_a_line_of_a_public_folder_is_not_counted(tmp_path):
    v = vendor(tmp_path)
    pub = tmp_path / "public"
    pub.mkdir()
    (pub / "open.h").write_text(SHARED + "\n", encoding="utf-8")
    f = tmp_path / "uses.cpp"
    f.write_text(SHARED + "\n", encoding="utf-8")
    assert run([str(f)], {"DRUMSPIKE_VENDOR_PRIVATE_DIRS": str(v)}).returncode == 1
    r = run([str(f)], {"DRUMSPIKE_VENDOR_PRIVATE_DIRS": str(v), "DRUMSPIKE_VENDOR_PUBLIC_DIRS": str(pub)})
    assert r.returncode == 0, r.stderr


def test_an_unset_folder_list_is_a_loud_fail(tmp_path):
    f = tmp_path / "x.md"
    f.write_text("text\n", encoding="utf-8")
    r = run([str(f)], {})
    assert r.returncode == 2
    assert "unset" in r.stderr
    assert run(["--allow-empty", str(f)], {}).returncode == 0


def test_a_missing_or_empty_folder_is_a_fail_not_a_pass(tmp_path):
    f = tmp_path / "x.md"
    f.write_text("text\n", encoding="utf-8")
    r = run([str(f)], {"DRUMSPIKE_VENDOR_PRIVATE_DIRS": str(tmp_path / "nowhere")})
    assert r.returncode == 2 and "missing" in r.stderr
    empty = tmp_path / "empty"
    empty.mkdir()
    r = run([str(f)], {"DRUMSPIKE_VENDOR_PRIVATE_DIRS": str(empty)})
    assert r.returncode == 2 and "no countable line" in r.stderr


def test_the_diff_mode_reads_only_added_lines(tmp_path):
    v = vendor(tmp_path)
    repo = tmp_path / "repo"
    (repo / "tools").mkdir(parents=True)
    (repo / "tools" / "check_vendor_leak.py").write_text((TOOLS / "check_vendor_leak.py").read_text(encoding="utf-8"),
                                                         encoding="utf-8")
    git = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid"]
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=repo, check=True)
    (repo / "a.cpp").write_text("int a;\n", encoding="utf-8")
    subprocess.run([*git, "add", "."], cwd=repo, check=True)
    subprocess.run([*git, "commit", "-q", "-m", "base"], cwd=repo, check=True)
    env = {k: v2 for k, v2 in os.environ.items() if not k.startswith("DRUMSPIKE_VENDOR_")}
    env["DRUMSPIKE_VENDOR_PRIVATE_DIRS"] = str(v)
    tool = [sys.executable, str(repo / "tools" / "check_vendor_leak.py"), "--diff", "HEAD"]
    assert subprocess.run(tool, cwd=repo, env=env, capture_output=True, text=True).returncode == 0
    (repo / "a.cpp").write_text(f"int a;\nint b;\n{SECRET}\n", encoding="utf-8")
    r = subprocess.run(tool, cwd=repo, env=env, capture_output=True, text=True)
    assert r.returncode == 1, r.stderr
    assert "a.cpp:3" in r.stderr


def test_an_import_or_include_line_is_no_copy(tmp_path):
    """Found on the first real run: `from dataclasses import dataclass` stands in a vendor build script."""
    v = tmp_path / "vendor"
    v.mkdir()
    imports = ["from dataclasses import dataclass, field", "#include <FloobLongHeaderNameOfTheLibrary.h>",
               "import subprocess, multiprocessing, pathlib", "using namespace floob::long_namespace_name;"]
    (v / "build.py").write_text("\n".join(imports) + "\n" + SECRET + "\n", encoding="utf-8")
    f = tmp_path / "own.py"
    f.write_text("\n".join(imports) + "\n", encoding="utf-8")
    r = run([str(f)], {"DRUMSPIKE_VENDOR_PRIVATE_DIRS": str(v)})
    assert r.returncode == 0, r.stderr
