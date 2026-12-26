"""#943 (DAW plugin): the smallest editor window (plugins/ara/src/editor.rs allows 320 x 240; a floating plugin window gets there).

At 320 x 240, 480 x 300 and 640 x 360 the plugin page cuts no label, covers no control and does not scroll sideways: with tracks
(a selected hit, two failed rows, a message), with a running job and a review queue, and with no ARA document. The top bar keeps
every control, and its two menus and the Export dialog open inside the window. The standalone page is not touched: the last test."""
import pytest

from app_support import open_project, shot_dir
from layout_audit import arm, audit, describe, reach
from test_host_deliver import payload as deliver_payload
from test_host_firstopen import K, S_, payload as states_payload, row
from test_host_page import FOUR, host_open
from test_host_song_time import TRACKS, rows_payload

SIZES = [(320, 240), (480, 300), (640, 360)]
ROOTS = ["#topbar", "#statusbar", "#lanesScroll .thead"]
MESSAGE = "Compare: the hits as detected. Your edits are kept."
TOPBAR = """() => [...document.querySelectorAll('#topbar button, #topbar [role="button"]')].filter(e => e.getClientRects().length)
    .map(e => e.id || e.className)"""
IDLE = "() => !FR.raf && FR.flags === 0"


@pytest.fixture
def host(host_app, make_project):
    host_open(host_app, make_project(tracks=TRACKS, seconds=6.0))
    host_app.evaluate("p => HT.take(p)", rows_payload())
    host_app.evaluate("p => { DLV.init(); DLV.take(p); }", deliver_payload())
    host_app.evaluate("() => CMP.apply({ available: true, on: false, tracks: 4, edits: 1, reason: '' })")
    host_app.evaluate("() => { B.appSettingsGet = async () => ({}); document.getElementById('hostIntro')?.remove(); return hostIntroInit(); }")
    yield host_app
    host_app.evaluate("""() => { hideProgress(); ['stReview', 'stReviewOk'].forEach(i => document.getElementById(i).classList.add('hidden'));
      HST.st = null; HST.gen = -1; HST.error = ''; HST.paint(); DLV.st = null; DLV.paint(); HT.rows = []; HT.gen = 0; HT.rebuild(); HT.paint(); setMsg(''); }""")
    host_app.set_viewport_size({"width": 1600, "height": 800})


def resize(page, size):
    page.set_viewport_size({"width": size[0], "height": size[1]})
    # every size here is low (under 520 px): the page answers the resize event, then it is quiet
    page.wait_for_function("h => innerHeight === h && document.body.classList.contains('hostLow') && document.body.classList.contains('hostStrip') === h < 260", arg=size[1])
    page.wait_for_function(IDLE)


def attention(page):
    rows = [row("q1", "Drums", "failed", "Drums: the plugin could not read the audio", [K], retry=True),
            row("q2", "Toms", "failed", "Toms: the plugin could not read the audio", [S_], retry=True)]
    page.evaluate("() => HST.init()")
    page.evaluate("p => HST.take(p)", states_payload(rows, "attention", "2 tracks need attention.", attention=2))
    page.evaluate("m => { S.sel = { track: S.order[0], index: 1 }; invalidateHits(S.order[0]); updateStatus(); setMsg(m); }", MESSAGE)
    page.wait_for_function(IDLE)


def busy(page):
    page.evaluate("""() => { const r = document.getElementById('stReview'); r.classList.remove('hidden'); r.textContent = '12 doubtful';
      document.getElementById('stReviewOk').classList.remove('hidden'); showProgress(40, 'Analyzing 2 of 4: Snare Top', true); }""")
    page.wait_for_function(IDLE)


def check(page, name, roots=ROOTS, then=None):
    arm(page)
    if then:
        then(page)   # state that the repaint of arm() would take back
    res = audit(page)
    bad = reach(page, roots)
    page.screenshot(path=str(shot_dir(f"small-{name}-{page.viewport_size['width']}x{page.viewport_size['height']}.png")))
    assert res["findings"] == [] and bad == [], describe(res) + "".join(f"\n  {b}" for b in bad)


@pytest.mark.parametrize("size", SIZES)
def test_the_page_with_tracks_cuts_no_label_and_covers_no_control(host, size):
    resize(host, (1000, 320))
    buttons = host.evaluate(TOPBAR)
    assert len(buttons) >= 6, buttons
    resize(host, size)
    attention(host)
    assert host.evaluate(TOPBAR) == buttons, (buttons, host.evaluate(TOPBAR))
    check(host, "tracks")


@pytest.mark.parametrize("size", SIZES)
def test_a_running_job_and_the_review_queue_fit_the_status_bar(host, size):
    resize(host, size)
    attention(host)
    check(host, "busy", then=busy)
    assert all(host.locator(i).is_visible() for i in ("#stReview", "#stReviewOk", "#progressCancel", "#progressText"))
    assert host.locator("#progressText").bounding_box()["width"] > 100


@pytest.mark.parametrize("size", SIZES)
def test_the_two_menus_and_the_export_dialog_open_inside_the_window(host, size):
    resize(host, size)
    attention(host)
    # no arm() here: its repaint resizes the window, and a resize closes the menus
    for button, menu in (("#hostMenuBtn", "#hostMenu"), ("#dlvBar .dlvC", "#dlvMenu")):
        host.click(button)
        host.wait_for_selector(menu, state="visible")
        box = host.locator(menu).bounding_box()
        assert box["x"] >= 0 and box["y"] >= 0 and box["x"] + box["width"] <= size[0] and box["y"] + box["height"] <= size[1], (menu, box)
        host.keyboard.press("Escape")
        host.wait_for_selector(menu, state="hidden")
    host.evaluate("() => openExport('all', null)")
    host.wait_for_function("() => EX.open")
    sizes = host.evaluate("""() => { const b = document.querySelector('#exportModal .modal-box'), k = b.getBoundingClientRect();
      return { wide: b.scrollWidth - b.clientWidth, out: [...b.querySelectorAll('button, input, select, .exDrag, .exDragHint')].filter(e => e.getClientRects().length)
        .filter(e => { const r = e.getBoundingClientRect(); return r.left < k.left - 1 || r.right > k.right + 1; }).map(e => e.id || e.className) }; }""")
    host.screenshot(path=str(shot_dir(f"small-export-{size[0]}x{size[1]}.png")))
    host.evaluate("() => exCancel()")
    assert sizes == {"wide": 0, "out": []}, sizes


def test_the_document_line_is_an_icon_with_its_sentence_in_the_tooltip(host):
    resize(host, SIZES[0])
    attention(host)
    line = host.locator("#hstLine .hstText")
    assert line.get_attribute("title") == "2 tracks need attention." and line.text_content() == "2 tracks need attention."
    assert line.bounding_box()["width"] < 24
    note = host.locator("#hostOutsideNote")
    assert note.bounding_box()["width"] < 24 and note.get_attribute("title").startswith(note.text_content())


@pytest.mark.parametrize("size", SIZES)
def test_the_page_with_no_ara_document_fits(host_app, make_project, size):
    host_open(host_app, make_project(tracks=()))
    host_app.evaluate("() => { B.hostStates = async () => null; HST.init(); }")
    resize(host_app, size)
    host_app.evaluate("p => HST.take(p)", {**states_payload([], "nocip", "No audio yet.", doc_id="unbound"), "mode": "no-ara"})
    host_app.wait_for_selector("#noAraLine")
    try:
        check(host_app, "noara", ["#topbar", "#statusbar", "#noAraLine"])
    finally:
        host_app.evaluate("() => { NOA.set(false); HST.st = null; HST.gen = -1; }")
        host_app.set_viewport_size({"width": 1600, "height": 800})


def test_the_standalone_page_has_none_of_the_small_window_rules(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    app.set_viewport_size({"width": 320, "height": 240})
    got = app.evaluate("""() => ({ wrap: getComputedStyle(document.getElementById('statusbar')).flexWrap,
        head: getComputedStyle(document.querySelector('#lanesScroll .thead')).width })""")
    app.set_viewport_size({"width": 1600, "height": 800})
    assert got == {"wrap": "nowrap", "head": "230px"}, got
