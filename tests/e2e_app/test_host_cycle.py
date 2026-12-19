"""#817: the loop (cycle) range of the DAW in the page (DAW plugin M1b19).

The plugin reads the loop of the host transport (plugins/ara/src/cycle.rs) and sends `{active, t0, t1}` in song seconds; static/hostsel.js
draws a thin band at the foot of the ruler. "Loop Selection in DAW" in the page menu asks the host through B.hostTransport.setCycle. The
band shows what the host reported, never what the page asked for. The standalone page has no band and no item."""
import pytest

from app_support import open_project
from test_host_page import FOUR, host_open
from test_host_menu import group, open_menu

NAMES = [n for n, *_ in FOUR]


@pytest.fixture
def host(host_app, make_project):
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("() => { setView(0, 6); window.__cyc = []; window.__loc = []; B.hostTransport = B.hostTransport || {}; appHostFollow(); B.hostTransport.send = m => B.hostTransport.onPosition && B.hostTransport.onPosition(m); B.hostTransport.locate = t => { window.__loc.push(t); return Promise.resolve(); }; B.hostTransport.setCycle = (a, b) => { window.__cyc.push([a, b]); return Promise.resolve(); }; B.hostTransport.send({ sid: S.sid, epoch: 1, t_ns: performance.now() * 1e6, pos: 0.5, playing: false }); }")
    host_app.wait_for_function("() => Math.abs(PH.v - 0.5) < 1e-9")
    yield host_app
    host_app.evaluate("() => DSHostSel.cycleEvent({ active: false })")


def settle(page):
    page.wait_for_function("() => !FR.raf && FR.flags === 0")


def geo(page):
    return page.evaluate("""() => { const c = document.getElementById('hostCycle'), r = c.getBoundingClientRect(), e = document.getElementById('editor').getBoundingClientRect(),
      k = document.getElementById('rulerClip').getBoundingClientRect(), s = DSHostSel.cycle();
      return { shown: getComputedStyle(c).display !== 'none', left: r.left - e.left, width: r.width, top: r.top, bottom: r.bottom, rtop: k.top, rbottom: k.bottom,
        want0: S.theadW + tToX(1.0, laneWidth()), want1: S.theadW + tToX(2.5, laneWidth()), text: c.textContent, title: c.title, s }; }""")


def test_the_band_lies_in_the_ruler_at_the_range_the_daw_reports(host):
    assert not geo(host)["shown"], "no loop: no band"
    host.evaluate("() => DSHostSel.cycleEvent({ active: true, t0: 1.0, t1: 2.5 })")
    settle(host)
    g = geo(host)
    assert g["shown"] and abs(g["left"] - g["want0"]) <= 1 and abs(g["left"] + g["width"] - g["want1"]) <= 1.5
    assert g["top"] >= g["rtop"] - 1 and g["bottom"] <= g["rbottom"] + 1, "in the ruler only"
    assert g["text"] == "" and g["title"], "no text; the tooltip says what it is"
    # the band follows the view
    host.evaluate("() => setView(0, 3)")
    settle(host)
    assert geo(host)["width"] > g["width"]


def test_off_empty_and_out_of_view_ranges_show_no_band(host):
    for c in ({"active": False}, {"active": True, "t0": 2.0, "t1": 2.0}, {"active": True, "t0": "x", "t1": 3}, None):
        host.evaluate("c => DSHostSel.cycleEvent(c)", c)
        settle(host)
        assert not geo(host)["shown"], c
    host.evaluate("() => { setView(0, 1); DSHostSel.cycleEvent({ active: true, t0: 3, t1: 4 }); }")
    settle(host)
    assert not geo(host)["shown"]


def test_loop_selection_sends_the_range_of_the_page_selection_in_song_time(host):
    host.evaluate("() => lnSetSel(S.order[0], 1.2, 3.4)")
    open_menu(host)
    group(host, "Transport")
    host.click('#hostMenu [data-host="host_loop_selection"]')
    host.wait_for_function("() => window.__cyc.length === 1")
    a, b = host.evaluate("() => window.__cyc[0]")
    assert abs(a - 1.2) < 1e-9 and abs(b - 3.4) < 1e-9
    assert not geo(host)["shown"], "the page draws no band of its own: the host reports the loop"


def test_loop_selection_without_a_range_uses_the_audition_window_of_the_hit(host):
    host.evaluate("() => { lnSetSel(null); const n = S.order[0]; S.events[n] = [{ t: 1.5, v: 100 }]; S.sel = { track: n, index: 0 }; }")
    t = host.evaluate("() => S.events[S.sel.track][0].t")
    host.evaluate("() => DSHostSel.loopSelection()")
    host.wait_for_function("() => window.__cyc.length === 1")
    a, b = host.evaluate("() => window.__cyc[0]")
    assert abs(a - max(0, t - 0.030)) < 1e-9 and abs(b - (t + 0.250)) < 1e-9


def test_the_status_line_after_the_action_uses_the_time_format_of_the_page(host):
    for mode in ("seconds", "barsbeats"):
        host.evaluate("m => { setCounter(m); lnSetSel(S.order[0], 1.2, 3.4); window.__cyc.length = 0; }", mode)
        host.evaluate("() => DSHostSel.loopSelection()")
        host.wait_for_function("() => document.getElementById('stMsg').textContent.startsWith('loop in the DAW')")
        got = host.evaluate("""() => { const [a, b] = window.__cyc[0], f = counterMode() === 'barsbeats' ? counterBarsBeats : t => fmt(t, 3) + ' s';
          return [document.getElementById('stMsg').textContent, `loop in the DAW: ${f(a)} to ${f(b)}`, counterMode()]; }""")
        assert got[0] == got[1], got
        if mode == "barsbeats":
            assert got[2] == "barsbeats" and " s" not in got[0], got
    host.evaluate("() => setCounter('seconds')")


def test_a_refusal_of_the_host_shows_as_one_short_line(host):
    host.evaluate("() => { B.hostTransport.setCycle = () => Promise.reject(new Error('LUNA does not offer a loop range to plugins')); lnSetSel(S.order[0], 1, 2); }")
    host.evaluate("() => DSHostSel.loopSelection()")
    host.wait_for_function("() => document.getElementById('stMsg').textContent.includes('does not offer a loop range')")


def test_with_no_selection_it_says_so_and_asks_nothing(host):
    host.evaluate("() => { lnSetSel(null); S.sel = null; }")
    host.evaluate("() => DSHostSel.loopSelection()")
    assert host.evaluate("() => window.__cyc.length") == 0
    assert "select a hit or a range" in host.evaluate("() => document.getElementById('stMsg').textContent")


def test_the_standalone_page_has_no_band_no_item_and_no_call(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    assert app.evaluate("() => document.getElementById('hostCycle')") is None
    app.evaluate("() => DSHostSel.cycleEvent({ active: true, t0: 1, t1: 2 })")
    assert app.evaluate("() => document.getElementById('hostCycle')") is None
    assert app.evaluate("() => DSHostSel.loopSelection ? 0 : 1") == 0
    assert app.evaluate("async () => await DSHostSel.loopSelection()") is False


# ---- the band takes no pointer: the ruler under it works, and its tooltip names the loop

def spots(page):
    """The centre of the band, and a point of the ruler above it at the same x (client coordinates)."""
    return page.evaluate("""() => { const b = document.getElementById('hostCycle').getBoundingClientRect(), r = document.getElementById('ruler').getBoundingClientRect();
      return { x: b.left + b.width / 2, y_band: b.top + b.height / 2, y_above: b.top - 5, ruler_top: r.top, ruler_title: document.getElementById('ruler').title, left: b.left, right: b.right }; }""")


def show_band(page):
    page.evaluate("() => { setView(0, 6); DSHostSel.cycleEvent({ active: true, t0: 1.0, t1: 4.0 }); }")
    settle(page)
    g = spots(page)
    assert g["y_above"] > g["ruler_top"], "the point above the band is in the ruler"
    return g


def click_at(page, x, y):
    page.evaluate("() => { window.__loc.length = 0; }")
    page.mouse.move(x, y)
    page.mouse.down()
    page.mouse.up()
    page.wait_for_function("() => window.__loc.length > 0", timeout=3000)
    return page.evaluate("() => window.__loc.slice()")


def test_a_click_on_the_band_locates_like_a_click_on_the_ruler_above_it(host):
    g = show_band(host)
    on_ruler = click_at(host, g["x"], g["y_above"])
    host.evaluate("() => { S.playhead = 5.5; }")   # elsewhere, so that the next click is a move again
    host.wait_for_function("() => window.__loc.some(t => Math.abs(t - 5.5) < 1e-9)")
    on_band = click_at(host, g["x"], g["y_band"])
    assert abs(on_ruler[-1] - on_band[-1]) < 1e-6 and 1.0 < on_band[-1] < 4.0, (on_ruler, on_band)


def drag_at(page, x, y, dx):
    page.evaluate("() => { window.__loc.length = 0; }")
    page.mouse.move(x, y)
    page.mouse.down()
    for k in range(1, 6):
        page.mouse.move(x + dx * k / 5, y)
    page.mouse.up()
    page.wait_for_function("() => window.__loc.length > 0 && Math.abs(window.__loc[window.__loc.length - 1] - PH.v) < 1e-9", timeout=3000)   # the last position is always sent
    return page.evaluate("() => ({ last: window.__loc[window.__loc.length - 1], ph: PH.v })")


def test_a_drag_that_starts_on_the_band_is_a_ruler_drag(host):
    g = show_band(host)
    a = drag_at(host, g["x"] - 20, g["y_above"], 60)
    host.evaluate("() => { S.playhead = 5.5; }")
    host.wait_for_function("() => Math.abs(window.__loc[window.__loc.length - 1] - 5.5) < 1e-9")
    b = drag_at(host, g["x"] - 20, g["y_band"], 60)
    assert abs(a["last"] - b["last"]) < 1e-6 and abs(a["ph"] - b["ph"]) < 1e-6, (a, b)
    assert abs(b["last"] - a["last"]) < 1e-6 and b["last"] > 1.0


def test_the_tooltip_names_the_loop_inside_the_band_and_is_the_rulers_own_elsewhere(host):
    g = show_band(host)
    host.mouse.move(g["x"], g["y_above"])
    assert host.evaluate("() => document.getElementById('ruler').title") == g["ruler_title"]
    host.mouse.move(g["x"], g["y_band"])
    assert host.evaluate("() => document.getElementById('ruler').title") == "Loop range of the DAW"
    host.mouse.move(g["right"] + 30, g["y_band"])
    assert host.evaluate("() => document.getElementById('ruler').title") == g["ruler_title"]
    host.mouse.move(g["x"], g["y_band"])
    host.mouse.move(g["x"], g["y_above"])
    assert host.evaluate("() => document.getElementById('ruler').title") == g["ruler_title"]


def test_these_tests_fail_when_the_band_takes_the_pointer(host):
    """The check can fail: with pointer-events auto the click on the band never reaches the ruler (the defect of the first head)."""
    g = show_band(host)
    host.evaluate("() => { document.getElementById('hostCycle').style.pointerEvents = 'auto'; window.__loc.length = 0; }")
    host.mouse.move(g["x"], g["y_band"])
    host.mouse.down()
    host.mouse.up()
    host.wait_for_timeout(400)
    assert host.evaluate("() => window.__loc.length") == 0, "a band with pointer-events auto swallows the click"
    host.mouse.move(g["x"], g["y_band"])
    assert host.evaluate("() => document.getElementById('hostCycle').matches(':hover')") is True
    host.evaluate("() => { document.getElementById('hostCycle').style.pointerEvents = ''; }")
