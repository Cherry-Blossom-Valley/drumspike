"""#644 finding 8: the Export dialog in a low DAW panel (host mode only).

A DAW editor panel is wide and low (about 1890 x 380, also 1100 x 300). The dialog lays out in three columns (tracks | formats | note), the note
about the MIDI tempo, the stretched clips and the start at song position 0, the line "No file will be replaced.", the buttons and the drop hint all
show with no scroll inside the dialog. The standalone twin proves the dialog with the mode off did not change (its size was measured before the change)."""
import pytest

from test_host_page import FOUR, analyzed, deliver_rows
from app_support import open_project

VIEWS = [(1890, 380), (1100, 300)]

MEASURE = """() => { const box = document.querySelector('#exportModal .modal-box'), b = box.getBoundingClientRect(), r = s => { const e = document.querySelector(s); return e ? e.getBoundingClientRect() : null; };
  const inside = s => { const x = r(s); return !!x && x.width > 0 && x.top >= b.top - 0.5 && x.bottom <= b.bottom + 0.5 && x.bottom <= innerHeight + 0.5 && x.top >= -0.5 && x.right <= innerWidth + 0.5 && x.left >= -0.5; };
  return { scrollH: box.scrollHeight, clientH: box.clientHeight, w: Math.round(b.width * 10) / 10, h: Math.round(b.height * 10) / 10,
    note: inside('#exHostNote'), replace: inside('#exReplace'), go: inside('#exGo'), cancel: inside('#exCancel'), drag: inside('#exDragMidi'), hint: inside('#exDragHint'),
    title: inside('#exportModal h3'), formats: inside('#exSpikes'), noteText: document.querySelector('#exHostNote').innerText, replaceText: document.querySelector('#exReplace').innerText }; }"""


def open_dialog(page):
    page.evaluate("() => openExport('all')")
    page.wait_for_function("() => !document.querySelector('#exportModal').classList.contains('hidden') && EX.open")


@pytest.mark.parametrize("width,height", VIEWS)
def test_the_dialog_fits_a_low_panel_without_a_scroll(host_app, make_project, width, height):
    host_app.set_viewport_size({"width": width, "height": height})
    analyzed(host_app, make_project(tracks=FOUR, seconds=6.0))
    deliver_rows(host_app)
    open_dialog(host_app)
    host_app.wait_for_function("() => !document.querySelector('#exHostNote').classList.contains('hidden') && document.querySelector('#exReplace').textContent !== ''")
    m = host_app.evaluate(MEASURE)
    print("HOSTFIT", width, height, m)
    assert m["scrollH"] <= m["clientH"], m
    assert all(m[k] for k in ("title", "formats", "note", "replace", "go", "cancel", "drag", "hint")), m
    assert "MIDI tempo" in m["noteText"] and "song position 0" in m["noteText"] and m["replaceText"] == "No file will be replaced.", m
    host_app.evaluate("() => exClose()")
    host_app.set_viewport_size({"width": 1600, "height": 800})


def test_the_dialog_with_stretched_clips_keeps_its_buttons_in_view(host_app, make_project):
    host_app.set_viewport_size({"width": 1890, "height": 380})
    analyzed(host_app, make_project(tracks=FOUR, seconds=6.0))
    deliver_rows(host_app)
    open_dialog(host_app)
    host_app.wait_for_function("() => !document.querySelector('#exHostNote').classList.contains('hidden')")
    srcs = host_app.evaluate("() => exHostRows().filter(r => exTrackSets().names.includes(r.id)).map(r => r.srcs[0])")
    host_app.evaluate("s => { EX.hostTempo = { source: 'ara', bpm: 97, steps: 1, stretched: s.slice(0, 2), timestretch: s.slice(2) }; exRender(); }", srcs)
    m = host_app.evaluate(MEASURE)
    assert "shows stretched" in m["noteText"] and "stretches in time" in m["noteText"], m
    assert m["go"] and m["cancel"] and m["drag"] and m["hint"], m
    host_app.evaluate("() => exClose()")
    host_app.set_viewport_size({"width": 1600, "height": 800})


def test_standalone_dialog_is_as_before(app, make_project):
    app.set_viewport_size({"width": 1890, "height": 380})
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    open_dialog(app)
    m = app.evaluate(MEASURE)
    print("STANDALONE", m)
    assert (m["w"], m["h"], m["scrollH"], m["clientH"]) == STANDALONE, m
    app.evaluate("() => exCancel()")
    app.set_viewport_size({"width": 1600, "height": 800})


# measured on main before the change: width, height, scrollHeight, clientHeight of the dialog box at 1890 x 380 (CSS px)
STANDALONE = (460, 304, 484, 302)
