"""#668: tools/ui_text_inventory.py finds the planted visible texts of each kind and
skips the planted code strings (a fixture folder in tmp_path, no repo file read)."""
import json
import subprocess
import sys
from pathlib import Path

import pytest

TOOLS = Path(__file__).resolve().parent.parent / "tools"
sys.path.insert(0, str(TOOLS))
import ui_text_inventory as uti  # noqa: E402

INDEX = """<!doctype html>
<html><head><title>Fixture page</title><style>.zzCssClass { color: red; }</style></head>
<body>
<button id="zzBtnId" class="btn zzClass" title="Tooltip planted here for the button" aria-label="Aria planted label">Planted Label</button>
<input id="zzInput" placeholder="Placeholder planted text" data-zz="zz-data-value">
<p class="zzHintBox hint">Hint planted in the page body.</p>
<div class="hidden"><span>Hidden planted words in a dialog</span></div>
<svg viewBox="0 0 10 10"><path d="M1 1L9 9zzPathData"/></svg>
<script>var zzInline = "Inline script text must not be read as html";</script>
</body></html>
"""

APP = r"""
// A comment with Comment planted words that nobody sees.
const zzSel = document.querySelector("#zzSelector .zz-class");
el.classList.add("zz-active-class");
el.addEventListener("zzpointerdown", () => {});
const zzPath = "static/zz/path/file.json";
const zzUrl = "http://localhost:8080/zz";
const svgD = "M10 20 L30 40 C1 2 3 4 5 6 Z";
ctx.font = "10px -apple-system, sans-serif";
statusEl.textContent = "Status planted text for the line";
el.title = "Tooltip planted in a script";
el.setAttribute("aria-label", "Aria label planted in a script");
input.placeholder = "Placeholder planted in a script";
const hintEl = { hint: "Hint planted in an object for the user" };
await askConfirm({ title: "Confirm planted question", body: `Really remove ${name} from the list of tracks?` });
throw new Error(`Error planted for ${n} tracks that failed`);
box.innerHTML = `<span class="zzSpan">Template html planted text</span><i title="Template tooltip planted"></i>`;
const re = /not a string "Regex planted words"/;
const zzKeyed = { "zz-quoted-key": 1, id: "zzObjectId", cmd: "zz.command.name" };
"""

DELIVER = 'el.textContent = "Plugin planted label text";\n'


@pytest.fixture
def fixture_root(tmp_path):
    (tmp_path / "index.html").write_text(INDEX, encoding="utf-8")
    (tmp_path / "app.js").write_text(APP, encoding="utf-8")
    (tmp_path / "deliver.js").write_text(DELIVER, encoding="utf-8")
    (tmp_path / "hostmenu.js").write_text(DELIVER.replace("Plugin", "Host"), encoding="utf-8")
    return tmp_path


def _by_text(items):
    return {i["text"]: i for i in items}


def test_finds_every_planted_text(fixture_root):
    got = _by_text(uti.inventory(fixture_root))
    want = {
        "Planted Label": "label",
        "Tooltip planted here for the button": "tooltip",
        "Aria planted label": "tooltip",
        "Placeholder planted text": "label",
        "Hint planted in the page body.": "hint",
        "Hidden planted words in a dialog": "other",
        "Status planted text for the line": "status",
        "Tooltip planted in a script": "tooltip",
        "Aria label planted in a script": "tooltip",
        "Placeholder planted in a script": "label",
        "Hint planted in an object for the user": "hint",
        "Confirm planted question": "confirm",
        "Really remove {} from the list of tracks?": "confirm",
        "Error planted for {} tracks that failed": "status",
        "Template html planted text": "label",
        "Template tooltip planted": "tooltip",
    }
    for text, kind in want.items():
        assert text in got, f"missing: {text}"
        assert got[text]["kind"] == kind, (text, got[text]["kind"])


def test_skips_planted_code_strings(fixture_root):
    texts = " | ".join(i["text"] for i in uti.inventory(fixture_root))
    for code in ("zzSelector", "zz-class", "zz-active-class", "zzpointerdown", "zz/path", "localhost", "M10 20",
                 "-apple-system", "zz-quoted-key", "zzObjectId", "zz.command.name", "zzPathData", "zzCssClass",
                 "zzBtnId", "zzClass", "zz-data-value", "Inline script", "Comment planted", "Regex planted",
                 "Fixture page", "zzSpan"):
        assert code not in texts, f"code string listed: {code}"


def test_fields_area_words_and_always(fixture_root):
    items = uti.inventory(fixture_root)
    got = _by_text(items)
    assert got["Plugin planted label text"]["area"] == "plugin"
    assert got["Host planted label text"]["area"] == "plugin"
    assert got["Planted Label"]["area"] == "shared"
    assert got["Tooltip planted here for the button"]["words"] == 6
    assert got["Planted Label"]["always"] is True
    assert got["Tooltip planted here for the button"]["always"] is False     # a tooltip
    assert got["Hidden planted words in a dialog"]["always"] is False        # starts hidden
    assert got["Confirm planted question"]["always"] is False
    row = got["Status planted text for the line"]
    assert row["file"] == "app.js" and row["line"] == 10
    assert set(row) == {"file", "line", "kind", "words", "area", "always", "text"}


def test_cli_check_json_and_report(fixture_root, tmp_path):
    tool = str(TOOLS / "ui_text_inventory.py")
    r = subprocess.run([sys.executable, tool, "--root", str(fixture_root), "--check"], capture_output=True, text=True)
    assert r.returncode == 0 and "texts found" in r.stdout
    r = subprocess.run([sys.executable, tool, "--root", str(fixture_root), "--format", "json"], capture_output=True, text=True)
    assert any(i["text"] == "Planted Label" for i in json.loads(r.stdout))
    out = tmp_path / "report.md"
    subprocess.run([sys.executable, tool, "--root", str(fixture_root), "--report", str(out)], check=True, capture_output=True)
    md = out.read_text(encoding="utf-8")
    assert "## Per file" in md and "## Per kind" in md and "longest texts" in md and "more than once" in md
    assert str(fixture_root) not in md


def test_check_fails_on_zero(tmp_path):
    empty = tmp_path / "empty"
    empty.mkdir()
    r = subprocess.run([sys.executable, str(TOOLS / "ui_text_inventory.py"), "--root", str(empty), "--check"],
                       capture_output=True, text=True)
    assert r.returncode == 1 and "0 texts" in r.stdout
