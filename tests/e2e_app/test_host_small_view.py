"""#631: the page is easy to use in a small plugin view (DAW plugin, hand check of 2026-12-06).

A plugin view in a DAW can be about 1040 x 380 CSS px. Four findings: the Export dialog opened scrolled to its bottom (title, track list and MIDI
options hidden); "Set Marker at Selection" was enabled in the host menu although markers are inert there (#555); the Re-analyze dialog named the audio
files of one DAW track alike; a long status line was cut with no way to read the rest. Each test runs at 1040 x 380 and fails before the change.
The standalone twins prove the page with the mode off did not change. No test starts a system drag or touches the pasteboard."""
import pytest

from app_support import inspect_track, open_project
from test_host_learn_row import A, B, build, rows, take
from test_host_page import FOUR, host_open
from test_subtracks import analyse

SMALL = {"width": 1040, "height": 380}


@pytest.fixture
def small(host_app):
    host_app.set_viewport_size(SMALL)
    yield host_app
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.fault = ''; HT.rebuild(); HT.paint(); }")
    host_app.set_viewport_size({"width": 1600, "height": 800})


def test_export_dialog_opens_at_the_top_with_its_buttons_in_view(small, make_project):
    host_open(small, make_project(tracks=FOUR, seconds=6.0))
    small.evaluate("() => openExport('all', null)")
    small.wait_for_function("() => !document.querySelector('#exportModal').classList.contains('hidden')")
    small.wait_for_function("() => EX.open")
    box = small.evaluate("""() => { const b = document.querySelector('#exportModal .modal-box'), r = e => document.querySelector(e).getBoundingClientRect(),
        h3 = r('#exportModal h3'), go = r('#exGo'), v = box => box.top >= b.getBoundingClientRect().top - 1 && box.bottom <= b.getBoundingClientRect().bottom + 1;
        return { top: b.scrollTop, scrolls: b.scrollHeight > b.clientHeight, title: v(h3), go: v(go), goInView: go.bottom <= innerHeight && go.top >= 0 }; }""")
    assert box["top"] == 0 and box["title"] and box["go"] and box["goInView"]
    small.evaluate("() => exCancel()")


def test_export_dialog_standalone_still_opens(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    app.evaluate("() => openExport('all', null)")
    app.wait_for_function("() => EX.open")
    assert app.evaluate("() => document.querySelector('#exportModal .modal-box').scrollTop") == 0
    app.evaluate("() => exCancel()")


def host_item(page, cmd):
    return page.evaluate("c => { const m = DSHostMenu.model().flatMap(g => g.items).find(i => i.id === c); return m ? m.enabled : null; }", cmd)


def test_set_marker_is_absent_in_host_mode(small, make_project):
    """#657: it was greyed (#631); a dead item is noise, so the panel does not show it."""
    host_open(small, make_project(tracks=FOUR, seconds=6.0))
    assert host_item(small, "markers_set") is None
    assert host_item(small, "zoom_in") is True   # the rule is for the one item


def test_set_marker_standalone_is_as_before(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    assert app.evaluate("() => DSShell.menuState().markers_set !== false") is True


def test_reanalyze_dialog_names_the_audio_files_of_a_daw_track(small, make_project, tmp_path):
    host_open(small, build(make_project, tmp_path))
    take(small, rows())
    analyse(small)
    small.evaluate("""() => { for (const n of ["Kick In", "Kick Sub"]) S.events[n][0].edited = true; }""")
    small.evaluate("() => startAnalysisGo()")
    small.wait_for_function("() => !document.querySelector('#reanalyzeModal').classList.contains('hidden')")
    text = small.locator("#reanalyzeMsg").inner_text()
    assert "audio file 1 of 2 of Drums (1 edited)" in text and "audio file 2 of 2 of Drums (1 edited)" in text, text
    assert "Kick In" not in text and "Kick Sub" not in text


def test_status_line_keeps_the_full_text_as_tooltip(small):
    long = "the long hint " * 30
    small.evaluate("t => setMsg(t)", long)
    assert small.evaluate("() => document.querySelector('#stMsg').title") == long
    small.evaluate("() => setMsg('short')")
    assert small.evaluate("() => document.querySelector('#stMsg').title") == "short"
