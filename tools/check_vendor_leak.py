"""The vendor-material guard: no line of a private vendor package reaches a commit, a PR body
or a ticket comment.

    uv run python tools/check_vendor_leak.py --diff origin/main
    uv run python tools/check_vendor_leak.py --text-file <pr-body-or-comment-draft>
    uv run python tools/check_vendor_leak.py <file>...

A vendor package under a non-disclosure licence (an SDK, its documents, its examples) stays
outside the repo. This guard compares text with the lines of such packages. The packages are
the folders of DRUMSPIKE_VENDOR_PRIVATE_DIRS (separated by ':', set per host, never in the
repo). Lines that also stand in the folders of DRUMSPIKE_VENDOR_PUBLIC_DIRS (open-source
code the vendor package repeats) are not counted.

A line counts when its text without white space has MIN_CHARS characters or more and it
holds a letter; shorter lines (a brace, `return 0;`) are in every program, and so is a line
that only imports a module or includes a header. An unset
DRUMSPIKE_VENDOR_PRIVATE_DIRS is a loud FAIL (exit 2), never a silent pass, unless
--allow-empty is given. A folder that is named but missing or without a countable line is
a FAIL (exit 2) too: a guard that cannot fire must not say "clean". A hit prints file:line
and exits 1; the vendor text itself is never printed.

tools/check_private.py is the guard for names; this one is the guard for copied text.
"""
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MIN_CHARS = 30
TEXT_SUFFIXES = {
    ".h", ".hpp", ".hh", ".c", ".cc", ".cpp", ".cxx", ".m", ".mm", ".rs", ".py", ".js", ".ts",
    ".txt", ".md", ".cmake", ".in", ".json", ".toml", ".yml", ".yaml", ".sh", ".html", ".htm",
    ".css", ".xml", ".plist", ".diff", ".patch", ".def", ".exp", ".r", ".swift", ".java",
}
SKIP_DIRS = {".git", "target", "node_modules", "__pycache__", ".venv"}
_SPACE = re.compile(r"\s+")
_LETTER = re.compile(r"[A-Za-z]")


def norm(line):
    """The comparable form of a line: no white space at all (an indent or a re-wrap of
    spaces does not hide a copy)."""
    return _SPACE.sub("", line)


# A line that only names a module or a header says nothing about the package: every program
# that uses the same library has it (`from dataclasses import dataclass`, `#include <vector>`).
_IMPORT = re.compile(r"\s*(from\s+[\w.]+\s+import\s+[\w.,\s*()]+|import\s+[\w.,\s]+|#\s*(include|import)\s*[<\"][^>\"]+[>\"]|"
                     r"using\s+(namespace\s+)?[\w:]+\s*;|use\s+[\w:{}*,\s]+;)\s*$")


def counts(line):
    n = norm(line)
    return len(n) >= MIN_CHARS and bool(_LETTER.search(n)) and not _IMPORT.match(line)


def dirs_of(var):
    raw = os.environ.get(var, "")
    return [Path(p).expanduser() for p in raw.split(":") if p.strip()]


def lines_of_dir(root):
    """The countable lines of the text files under `root`, normalized."""
    out = set()
    for d, dirnames, filenames in os.walk(root):
        dirnames[:] = [x for x in dirnames if x not in SKIP_DIRS]
        for name in filenames:
            p = Path(d) / name
            if p.suffix.lower() not in TEXT_SUFFIXES and name != "CMakeLists.txt":
                continue
            try:
                text = p.read_text(encoding="utf-8", errors="ignore")
            except OSError:
                continue
            out.update(norm(ln) for ln in text.splitlines() if counts(ln))
    return out


def vendor_lines():
    """The set the guard compares with: private lines minus public lines. Exits 2 when a
    named private folder is missing or gives no line."""
    private = set()
    for d in dirs_of("DRUMSPIKE_VENDOR_PRIVATE_DIRS"):
        if not d.is_dir():
            print(f"FAIL: vendor folder is missing: {d}", file=sys.stderr)
            raise SystemExit(2)
        got = lines_of_dir(d)
        if not got:
            print(f"FAIL: vendor folder has no countable line: {d}", file=sys.stderr)
            raise SystemExit(2)
        private |= got
    for d in dirs_of("DRUMSPIKE_VENDOR_PUBLIC_DIRS"):
        if d.is_dir():
            private -= lines_of_dir(d)
    return private


def check_lines(lines, label, vendor):
    """The hits of one text: [(label, lineno)]."""
    return [(label, i) for i, line in enumerate(lines, start=1) if counts(line) and norm(line) in vendor]


def added_lines_of_diff(base):
    """[(path, lineno, text)] of the lines the working tree and HEAD add against `base`."""
    r = subprocess.run(["git", "diff", "--unified=0", "--no-color", base], capture_output=True, text=True,
                       cwd=ROOT, check=False)
    if r.returncode != 0:
        print(f"FAIL: git diff {base}: {r.stderr.strip()}", file=sys.stderr)
        raise SystemExit(2)
    out, path, lineno = [], None, 0
    for line in r.stdout.splitlines():
        if line.startswith("+++ "):
            path = line[6:] if line.startswith("+++ b/") else None
        elif line.startswith("@@"):
            m = re.search(r"\+(\d+)", line)
            lineno = int(m.group(1)) if m else 0
        elif line.startswith("+") and not line.startswith("+++") and path:
            out.append((path, lineno, line[1:]))
            lineno += 1
    return out


def main(argv):
    allow_empty = "--allow-empty" in argv
    argv = [a for a in argv if a != "--allow-empty"]
    if "DRUMSPIKE_VENDOR_PRIVATE_DIRS" not in os.environ and not allow_empty:
        print("FAIL: DRUMSPIKE_VENDOR_PRIVATE_DIRS is unset: the guard cannot fire. Set it on this host "
              "(or pass --allow-empty on a host that has no vendor package).", file=sys.stderr)
        return 2
    vendor = vendor_lines()
    hits = []
    if argv[:1] == ["--diff"] and len(argv) == 2:
        for path, lineno, text in added_lines_of_diff(argv[1]):
            if counts(text) and norm(text) in vendor:
                hits.append((path, lineno))
    elif argv[:1] == ["--text-file"] and len(argv) == 2:
        p = Path(argv[1])
        hits = check_lines(p.read_text(encoding="utf-8", errors="ignore").splitlines(), p.name, vendor)
    elif argv and not argv[0].startswith("--"):
        for a in argv:
            p = Path(a)
            hits += check_lines(p.read_text(encoding="utf-8", errors="ignore").splitlines(), a, vendor)
    else:
        print(__doc__, file=sys.stderr)
        return 2
    for label, lineno in hits:
        print(f"{label}:{lineno}: a line of a private vendor package", file=sys.stderr)
    if hits:
        print(f"FAIL: {len(hits)} line(s) of a private vendor package", file=sys.stderr)
        return 1
    print(f"ok: no vendor line ({len(vendor)} vendor lines compared)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
