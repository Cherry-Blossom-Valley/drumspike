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


def test_the_standalone_page_shows_nothing_of_it(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    app.evaluate("p => HST.take(p)", states("no-ara"))
    assert app.evaluate("() => document.querySelectorAll('#noAraLine, #noAraStyle').length") == 0
    assert app.evaluate("() => NOA.on") is False
    assert all(shown(app, c) for c in CONTROLS)
