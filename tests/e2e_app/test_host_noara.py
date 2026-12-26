"""#747 (DAW plugin): a DAW that loads the plugin as a plain effect (no ARA document) is told at once.

The plugin answers plugin_host_states with mode "no-ara" for an editor with no document (plugins/ara/src/editor.rs unbound_states;
its own stages are editor-no-ara and editor-no-ara-fault). static/hostnoara.js only shows it: one short line with an icon in the empty
area, the how-to per DAW in its tooltip, and no Add Tracks, Analyze or Export control. A states answer with no mode (a plugin with a
document) and the standalone page show nothing of it."""
import pytest

from test_host_page import FOUR, host_open
from app_support import open_project, shot_dir

DAWS = ["LUNA", "Pro Tools", "Studio One", "Logic", "REAPER", "Cubase"]
CONTROLS = ["#addTracksBtn", "#analyzeAllBtn", "#exportAllBtn"]


def states(mode=None):
    p = {"gen": 1, "doc_id": "unbound", "doc": {"state": "nocip", "text": "No audio yet.", "n": 0, "m": 0, "hits": 0, "attention": 0}, "rows": []}
    if mode:
        p["mode"] = mode
    return p


def shown(page, sel):
    return page.evaluate("s => { const e = document.querySelector(s); return !!e && e.getClientRects().length > 0; }", sel)


@pytest.fixture
def noara(host_app, make_project):
    host_open(host_app, make_project(tracks=()))
    host_app.wait_for_function("() => S.order.length === 0 && document.querySelector('.empty-state')")
    host_app.evaluate("() => { B.hostStates = async () => window.__answer || null; HST.init(); }")
    yield host_app
    host_app.evaluate("() => { NOA.set(false); HST.st = null; HST.gen = -1; }")


def test_a_plugin_with_no_ara_document_says_so_in_one_short_line_with_the_how_to_in_the_tooltip(noara):
    assert shown(noara, "#analyzeAllBtn") and shown(noara, "#exportAllBtn")   # before the answer: the controls are there (Add Tracks is already absent in every host page)
    noara.evaluate("p => HST.take(p)", states("no-ara"))
    noara.wait_for_selector("#noAraLine")
    line = noara.locator("#noAraLine")
    assert line.inner_text() == "No ARA: insert as ARA extension"
    assert line.locator("svg").count() == 1 and line.get_attribute("role") == "status"
    tip = line.get_attribute("title")
    assert all(d in tip for d in DAWS), tip
    assert "ARA extension" in tip and "plain effect" in tip
    assert all(not shown(noara, c) for c in CONTROLS)
    assert not shown(noara, ".empty-state.hostEmpty") and not shown(noara, "#hstLine")   # the one line is the whole message
    assert noara.locator("#noAraLine").count() == 1


def test_the_line_comes_back_when_the_page_draws_the_lanes_again(noara):
    noara.evaluate("p => HST.take(p)", states("no-ara"))
    noara.wait_for_selector("#noAraLine")
    noara.evaluate("() => { document.getElementById('lanesScroll').innerHTML = ''; }")
    noara.wait_for_selector("#noAraLine")
    assert noara.locator("#noAraLine").count() == 1


@pytest.mark.parametrize("size", [(1316, 420), (1000, 320)])
def test_the_line_fits_the_window_and_nothing_is_cut_or_overlaps(noara, size):
    from layout_audit import audit
    noara.set_viewport_size({"width": size[0], "height": size[1]})
    noara.evaluate("p => HST.take(p)", states("no-ara"))
    noara.wait_for_selector("#noAraLine")
    box = noara.evaluate("""() => { const r = document.getElementById('noAraLine').getBoundingClientRect(), t = document.querySelector('#noAraLine .noAraText');
      return { l: r.left, r: r.right, t: r.top, b: r.bottom, cut: t.scrollWidth > t.clientWidth, w: innerWidth, h: innerHeight }; }""")
    assert box["l"] >= 0 and box["r"] <= box["w"] and box["t"] >= 0 and box["b"] <= box["h"] and not box["cut"], box
    res = audit(noara)
    assert res["findings"] == [], res["findings"]
    noara.screenshot(path=str(shot_dir(f"host-no-ara-{size[0]}x{size[1]}.png")))


def test_a_states_answer_with_no_mode_shows_nothing_and_a_later_answer_without_it_removes_the_line(noara):
    noara.evaluate("p => HST.take(p)", states())
    assert noara.locator("#noAraLine").count() == 0 and shown(noara, "#analyzeAllBtn")
    assert noara.evaluate("() => document.getElementById('noAraStyle') === null && !document.body.classList.contains('noara')")
    noara.evaluate("p => HST.take(p)", states("no-ara"))
    noara.wait_for_selector("#noAraLine")
    noara.evaluate("p => HST.take(p)", {**states(), "gen": 2})
    assert noara.locator("#noAraLine").count() == 0 and shown(noara, "#analyzeAllBtn")


@pytest.mark.parametrize("size", [(1600, 800), (1000, 320)])
def test_no_drag_handle_and_no_separator_of_it_show_without_ara(noara, size):
    """#940: a plain insert has nothing to drag: the handle of the top bar, its menu button and its separator are hidden."""
    from layout_audit import audit
    noara.set_viewport_size({"width": size[0], "height": size[1]})
    none = {"state": "none", "n": 0, "why": "no hits"}
    noara.evaluate("p => { DLV.st = null; DLV.ready = false; DLV.init(); DLV.take(p); }", {"gen": 1, "rows": [], "merged": none})
    noara.wait_for_selector("#dlvBar .dlvH")
    wide = size[0] > 1500   # a narrower DAW panel has no separator lines at all (style.css)
    assert shown(noara, "#dlvBar .dlvC") and shown(noara, "#dlvBar + .sep") == wide   # before the answer: the bar is there
    noara.evaluate("p => HST.take(p)", states("no-ara"))
    noara.wait_for_selector("#noAraLine")
    assert noara.evaluate("() => [...document.querySelectorAll('.dlvH, .dlvC')].filter(e => e.getClientRects().length).length") == 0
    assert not shown(noara, "#dlvBar + .sep")
    res = audit(noara)
    assert res["findings"] == [], res["findings"]
    noara.evaluate("p => HST.take(p)", {**states(), "gen": 2})
    assert shown(noara, "#dlvBar .dlvH") and shown(noara, "#dlvBar + .sep") == wide
    noara.evaluate("() => { DLV.st = null; DLV.paint(); }")


# #754: the commands that need tracks say the line instead of doing nothing
GONE = ["analyze_all", "analyze_track", "reanalyze_selection", "export", "export_again", "learn_this", "learn_not", "learn_forget_this",
        "learn_filter", "learn_forget"]
SERVICE = ("analyze_start", "reanalyze_selection", "export_midi", "export_spikes", "export_layer", "track_learn_mark", "track_learn_flip",
           "track_learn_forget", "track_learn_forget_at", "track_learn_remove", "track_learn_set")
LINE = "No ARA: insert as ARA extension"


def panel_ids(page):
    return page.evaluate("() => DSHostMenu.model().flatMap(g => g.items.map(i => i.id))")


def msg(page):
    return page.evaluate("() => document.querySelector('#stMsg').textContent")


def press_all(page):
    """Cmd+E, the key of Re-analyze Selection and Learn This, and every refused command through its menu event."""
    for key in ("Meta+E", "Shift+R", "K"):
        page.evaluate("() => setMsg('')")
        page.keyboard.press(key)
        page.wait_for_timeout(150)
        yield key, msg(page)
    for cid in GONE:
        page.evaluate("() => setMsg('')")
        page.evaluate("id => DSShell.menu({ id })", cid)
        page.wait_for_timeout(100)
        yield cid, msg(page)


def test_no_ara_mode_takes_the_commands_that_need_tracks_out_of_the_menu_and_the_keys_say_the_line(noara):
    assert all(c in panel_ids(noara) for c in ("analyze_all", "export", "learn_this"))   # before the answer: as on main
    noara.evaluate("p => HST.take(p)", states("no-ara"))
    noara.wait_for_selector("#noAraLine")
    assert [c for c in GONE if c in panel_ids(noara)] == []
    n0 = len(noara.invokes)
    got = list(press_all(noara))
    assert all(text == LINE for _, text in got), got
    assert calls_after(noara, n0) == []


def calls_after(page, n0):
    return [c for c in page.invokes[n0:] if c in SERVICE or c.startswith("export")]


def test_fault_run_with_the_hook_off_the_keys_do_not_say_the_line(noara):
    noara.evaluate("p => HST.take(p)", states("no-ara"))
    noara.wait_for_selector("#noAraLine")
    noara.evaluate("() => { window.__refused = NOA_REFUSED.splice(0); }")   # the hook off
    try:
        got = list(press_all(noara))
        assert any(text != LINE for _, text in got), got   # the test above fails here: it needs every text to be the line
        assert [c for c in GONE if c not in panel_ids(noara) and c != "export_again"] == []   # Export Again is never in a DAW panel
    finally:
        noara.evaluate("() => NOA_REFUSED.push(...window.__refused)")


def test_with_the_mode_off_the_menu_and_the_keys_are_as_on_main(noara):
    noara.evaluate("p => HST.take(p)", states("no-ara"))
    noara.wait_for_selector("#noAraLine")
    noara.evaluate("p => HST.take(p)", {**states(), "gen": 2})
    assert noara.locator("#noAraLine").count() == 0
    ids = panel_ids(noara)
    assert all(c in ids for c in ("analyze_all", "analyze_track", "export", "learn_this"))
    noara.evaluate("() => setMsg('')")
    noara.keyboard.press("Shift+R")
    noara.wait_for_timeout(150)
    assert msg(noara) != LINE


def test_the_standalone_page_shows_nothing_of_it(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    app.evaluate("p => HST.take(p)", states("no-ara"))
    assert app.evaluate("() => document.querySelectorAll('#noAraLine, #noAraStyle').length") == 0
    assert app.evaluate("() => NOA.on") is False
    assert all(shown(app, c) for c in CONTROLS)


def test_in_the_audio_unit_host_process_the_line_says_rosetta(noara):
    noara.evaluate("p => HST.take(p)", {**states("no-ara"), "outOfProcess": True})
    noara.wait_for_selector("#noAraLine")
    line = noara.locator("#noAraLine")
    assert line.inner_text() == "No ARA: open Logic with Rosetta"
    title = line.get_attribute("title")
    assert "Rosetta" in title and len(title.splitlines()) <= 3
    noara.evaluate("p => HST.take(p)", states("no-ara"))   # the field gone: the plain line again
    assert noara.locator("#noAraLine").inner_text() == "No ARA: insert as ARA extension"
