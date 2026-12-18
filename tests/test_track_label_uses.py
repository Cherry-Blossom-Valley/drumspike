"""#569: every text of the page that names a track for the user calls the one helper `trackLabel` (static/state.js).

A key goes only into a command, a data attribute or a map key. This test searches the page code for a template
literal that puts a track key into a status text, an undo label, a dialog, a tooltip or a menu title without the
helper. A remaining use needs a reason in ALLOWED; the list is the review of the places. The behaviour in a DAW
(machine names as keys) is proved by tests/e2e_app/test_host_leftovers.py."""

import re
from pathlib import Path

STATIC = Path(__file__).resolve().parent.parent / "static"
KEYS = r"(?:name|n|o|track|trk|src|dst|nm|S\.selTrack|S\.sel\.track|sel\.track|INS\.name|[a-z]{1,3}\.track|[a-z]{1,3}\.follows|t\.follows)"
SINK = re.compile(r"(setMsg|setMsgBg|pushGroup|askConfirm|showProgress|\.textContent\s*=|\.title\s*=|title:|msg:)")
USE = re.compile(r"\$\{" + KEYS + r"\}")
# (file, text of the use) -> why the key is right there
ALLOWED = {
    ("addtracks.js", "${src.name || src.row.dataset.stem}"): "the Add Tracks dialog lists audio files before a track exists; standalone only",
    ("addtracks.js", "${r.name}"): "a rejected audio file of the Add Tracks dialog (a file stem, no track yet)",
    ("addtracks.js", "${b.name}"): "an audio file of the Add Tracks dialog that failed (a file stem, no track yet)",
    ("addtracks.js", "${r.name}"): "a kit preset or a rejected file (not a track)",
    ("files.js", "${r.name}"): "a project name",
    ("files.js", "${s.name}"): "a project name",
    ("session.js", "${r.name}"): "a project name",
    ("session.js", "${name}"): "a project name (closed ...)",
    ("tempomap.js", "${name}"): "the file name of an imported MIDI file",
    ("plugins.js", "${name}"): "the name of an audio output device",
    ("commands.js", "${name}"): "the name of a zoom preset",
    ("deliver.js", "${n}"): "a count of files",
    ("export.js", "${n}"): "a count of files",
    ("addtracks.js", "${n}"): "a count of tracks",
    ("hosttime.js", "${n}"): "a count of hits",
    ("mixer.js", "${o.label} ${o.fmt(v)}"): "not a track",
    ("status.js", "${n}"): "a number typed by the user",
    ("files.js", "${name}"): "a project name in the Save anyway dialog",
    ("tracks.js", "${n}"): "a count of hits",
    ("velocity.js", "${n}"): "a count of hits",
    ("tracks.js", "${k}"): "a count of sources",
    ("analysis.js", "${n}"): "a count",
    ("tracks.js", "${to}"): "the new name typed by the user in the standalone app (no display name there)",
}
# a file that the helper is not applied to by design
SKIP_FILES = {"state.js", "backend.js", "agent.js"}


def uses():
    for path in sorted(STATIC.glob("*.js")):
        if path.name in SKIP_FILES:
            continue
        for i, line in enumerate(path.read_text().splitlines(), 1):
            if not SINK.search(line):
                continue
            for m in USE.finditer(line):
                yield path.name, i, m.group(0), line.strip()


def test_no_text_of_the_page_holds_a_track_key_without_the_label_helper():
    bad = [(f, i, u, line[:110]) for f, i, u, line in uses() if (f, u) not in ALLOWED]
    assert not bad, "a track key goes into a text without trackLabel(): " + "\n".join(map(str, bad))


def test_the_label_helper_returns_the_display_name_else_the_key():
    src = (STATIC / "state.js").read_text()
    assert "t.display_name" in src.split("function trackLabel(key)")[1].split("\n")[0]
