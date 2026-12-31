"""The selector of the targeted plugin gate: changed paths -> areas -> stages (data: gate_areas.json).

check.py loads this file by its path (it runs under `python3 -I`); tests/test_plugin_gate_select.py
tests it. It imports only the standard library and runs no stage.
"""

from __future__ import annotations

import fnmatch
import json
import subprocess
from pathlib import Path

DATA = Path(__file__).resolve().with_name("gate_areas.json")


def load() -> dict:
    return json.loads(DATA.read_text(encoding="utf-8"))


def match(path: str, data: dict):
    """The entry of the map for this path: a list of areas, "all", or None (no entry)."""
    for glob, areas in data["map"]:
        if fnmatch.fnmatchcase(path, glob):
            return areas
    return None


def select(files: list, order: list, data: dict) -> dict:
    """What a change of `files` needs. `order` is the stage order of a full run; the answer keeps it.
    Returns {"areas": {area: [files]}, "all": [(path, why)], "stages": "all" or [names]}."""
    areas: dict = {}
    full = []
    for path in files:
        got = match(path, data)
        if got is None:
            full.append((path, "unknown path"))
        elif got == "all":
            full.append((path, "shared code"))
        else:
            for area in got:
                areas.setdefault(area, []).append(path)
    if full:
        return {"areas": areas, "all": full, "stages": "all"}
    needs = data["needs"]
    wanted = set(data["smoke"]) | set(needs.get("*", []))
    wanted.update(name for name, tags in data["stages"].items() if set(tags) & set(areas))
    for name in list(wanted):
        wanted.update(needs.get(name, []))
    return {"areas": areas, "all": full, "stages": [s for s in order if s in wanted]}


def changed_files(root: Path, base: str) -> list:
    """The paths that differ: the commits since the merge base with `base`, and what the working tree
    holds beyond HEAD (the build takes the working tree). A rename gives both names."""

    def git(*args: str) -> list:
        out = subprocess.run(["git", "-C", str(root), *args], capture_output=True, check=True, text=True).stdout
        return [p for p in out.split("\0") if p]

    committed = git("diff", "--name-only", "--no-renames", "-z", f"{base}...HEAD")
    dirty = git("diff", "--name-only", "--no-renames", "-z", "HEAD")
    new = git("ls-files", "--others", "--exclude-standard", "-z")
    return sorted(set(committed + dirty + new))


def report(result: dict, total: int, base: str) -> str:
    lines = [f"targeted gate against {base}"]
    for area, files in sorted(result["areas"].items()):
        lines.append(f"area {area}: {', '.join(files)}")
    for path, why in result["all"]:
        lines.append(f"all stages: {path} ({why})")
    if result["stages"] == "all":
        lines.append(f"stages: all ({total})")
    else:
        if not result["areas"]:
            lines.append("no area changed: the smoke list only")
        lines.append(f"stages ({len(result['stages'])} of {total}): {' '.join(result['stages'])}")
    return "\n".join(lines)
