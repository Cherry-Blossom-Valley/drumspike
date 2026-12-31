"""The targeted gate of the DAW plugin (plugins/ara): every stage has areas, every source file has a
map entry, and a change selects the stages it needs. No stage runs here."""
import ast
import importlib.util

import pytest

from helpers import ROOT

ARA = ROOT / "plugins/ara"

_spec = importlib.util.spec_from_file_location("gate_select", ARA / "gate_select.py")
sel = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(sel)

DATA = sel.load()


def assigned(name):
    """The value node of a module-level assignment in check.py (read, not imported)."""
    for node in ast.parse((ARA / "check.py").read_text(encoding="utf-8")).body:
        if isinstance(node, ast.Assign) and getattr(node.targets[0], "id", "") == name:
            return node.value
    raise AssertionError(f"check.py has no {name}")


TABLE = [k.value for k in assigned("STAGES").keys]
ORDER = ast.literal_eval(assigned("ORDER"))


def mapped_files():
    files = [p for d in ("src", "patches") for p in (ARA / d).rglob("*") if p.is_file() and p.name != ".DS_Store"]
    files += [p for p in (ROOT / "static").glob("host*") if p.is_file()]
    return [p.relative_to(ROOT).as_posix() for p in files]


def test_every_stage_has_areas_and_no_other_stage_is_tagged():
    assert [s for s in TABLE if not DATA["stages"].get(s)] == []
    assert sorted(set(DATA["stages"]) - set(TABLE)) == []


def test_every_area_name_is_known():
    used = {a for tags in DATA["stages"].values() for a in tags}
    used |= {a for _glob, areas in DATA["map"] if areas != "all" for a in areas}
    assert sorted(used - set(DATA["areas"])) == []


def test_a_fault_stage_has_the_areas_of_its_main_stage():
    stages = DATA["stages"]
    assert [s for s in stages if s.endswith("-fault") and s[:-6] in stages and stages[s] != stages[s[:-6]]] == []


def test_smoke_and_needed_stages_exist_in_the_full_run():
    needed = [n for names in DATA["needs"].values() for n in names]
    assert sorted((set(DATA["smoke"]) | set(needed)) - set(ORDER)) == []
    assert 10 <= len(DATA["smoke"]) <= 15


def test_every_plugin_source_patch_and_host_file_has_a_map_entry():
    files = mapped_files()
    assert "plugins/ara/src/lib.rs" in files and "static/hostsel.js" in files
    assert [f for f in files if sel.match(f, DATA) is None] == []


def expected(*areas):
    wanted = set(DATA["smoke"]) | {s for s, tags in DATA["stages"].items() if set(tags) & set(areas)}
    return [s for s in ORDER if s in wanted]


def test_a_page_file_selects_the_page_set_and_smoke():
    got = sel.select(["static/hostsel.js"], ORDER, DATA)
    assert got["stages"] == expected("page")
    assert "editor-selection" in got["stages"] and "render" not in got["stages"]


def test_a_patch_file_selects_the_formats_set_and_smoke():
    got = sel.select(["plugins/ara/patches/clap-wrapper-0.18.0-aax-transport.patch"], ORDER, DATA)
    assert got["stages"] == expected("formats")
    assert "conformance" in got["stages"] and "editor-selection" not in got["stages"]


@pytest.mark.parametrize("path", ["plugins/ara/src/lib.rs", "crates/drumspike-core/src/lib.rs", "static/app.js", "new-file"])
def test_shared_code_and_unknown_paths_select_all(path):
    assert sel.select(["static/hostsel.js", path], ORDER, DATA)["stages"] == "all"


def test_documents_select_the_smoke_list_only():
    got = sel.select(["docs/x.md", "plugins/ara/README.md"], ORDER, DATA)
    assert got["stages"] == expected()
    assert sorted(got["stages"]) == sorted(DATA["smoke"])


def test_a_fault_stage_brings_the_stage_it_needs():
    data = {**DATA, "smoke": [], "map": [["x", ["page"]]], "stages": {"archive-paths-fault": ["page"]}}
    assert sel.select(["x"], ORDER, data)["stages"] == ["fixture", "reference", "archive", "archive-paths-fault"]


def test_every_stage_of_the_table_is_in_the_full_run():
    # a stage outside ORDER runs in no gate; make-fixture is a helper that only writes the fixture
    assert sorted(set(TABLE) - set(ORDER) - {"make-fixture"}) == []
