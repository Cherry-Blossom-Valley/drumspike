"""#644 findings 4 and 5: the fixed rows of the page in a low DAW panel (host mode only).

A DAW editor panel is low and wide (about 1890 x 400). The top bar with the drag handles and the blue drop hint must stay one row down to 1000 px
wide, the one handle stays 24 px high (#673: the permanent hint is gone, the drop hint is a banner while a drag runs), and the three fixed rows (top bar, info line, status bar) take at most 70 px. The
standalone twins prove the page with the mode off did not change by one pixel (the numbers were measured on main before the change)."""
import pytest

from test_host_deliver import payload
from test_host_page import FOUR, host_open
from app_support import open_project

HEIGHT = 400
WIDTHS = [1000, 1100, 1500, 1890]
FIXED_LIMIT = 70

MEASURE = """() => { const h = s => { const e = document.querySelector(s); return e ? e.getBoundingClientRect().height : 0; };
  const hs = [...document.querySelectorAll('#dlvBar .dlvH')].map(e => e.getBoundingClientRect().height);
  const kids = [...document.querySelectorAll('#topbar > *')].filter(e => e.offsetParent !== null).map(e => e.getBoundingClientRect());
  return { top: h('#topbar'), info: document.querySelector('#statusbar #infoLine') ? 0 : h('#infoLine'), status: h('#statusbar'), handles: hs, rows: new Set(kids.map(r => Math.round(r.top + r.height / 2))).size,
    hint: document.querySelectorAll('#dlvHint').length,
    scrollW: document.documentElement.scrollWidth, innerW: innerWidth }; }"""


@pytest.fixture
def chrome(host_app, make_project):
    host_app.set_viewport_size({"width": 1890, "height": HEIGHT})
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("p => DLV.take(p)", payload())
    host_app.wait_for_function("() => document.querySelectorAll('#dlvBar .dlvH').length === 1")
    yield host_app
    host_app.set_viewport_size({"width": 1600, "height": 800})


def measure(page, width):
    if page.evaluate("() => innerWidth") != width:   # the wait is false before the resize
        page.set_viewport_size({"width": width, "height": HEIGHT})
        page.wait_for_function("w => innerWidth === w", arg=width)
    # #674: innerWidth changes before the frame of the resize: the lanes keep their old width until the observer measured the editor again
    page.wait_for_function("() => !FR.raf && FR.flags === 0 && GEO.editorW === document.querySelector('#editor').clientWidth")
    return page.evaluate(MEASURE)


@pytest.mark.parametrize("width", WIDTHS)
def test_the_top_bar_is_one_row_with_one_big_handle(chrome, width):
    m = measure(chrome, width)
    print("MEASURE", width, m)
    assert len(m["handles"]) == 1 and min(m["handles"]) >= 24, m
    assert m["hint"] == 0, "no permanent hint in the top bar"
    assert m["scrollW"] <= m["innerW"], m
    assert m["rows"] == 1, m


@pytest.mark.parametrize("width", WIDTHS)
def test_the_fixed_rows_take_at_most_70_px(chrome, width):
    m = measure(chrome, width)
    total = m["top"] + m["info"] + m["status"]   # info is 0 when it shares the status bar
    print("FIXED", width, total)
    assert total <= FIXED_LIMIT, m


@pytest.mark.parametrize("width", WIDTHS)
def test_standalone_fixed_rows_are_as_before(app, make_project, width):
    app.set_viewport_size({"width": 1890, "height": HEIGHT})
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    m = measure(app, width)
    print("STANDALONE", width, m)
    assert (m["top"], m["info"], m["status"]) == pytest.approx(STANDALONE[width], abs=0.01), m
    app.set_viewport_size({"width": 1600, "height": 800})


# measured on main before the change (top bar, info line, status bar), in CSS px
# #689 round 2: the standalone toolbar is one row down to 900 px (1000 px was two rows, 83; Feedback wrapped alone at 1024) and tighter under 1100 px (45)
STANDALONE = {1000: (41, 0, 26.390625), 1100: (41, 0, 26.390625), 1500: (45, 0, 26.390625), 1890: (45, 0, 26.390625)}   # #735: the top bar is 4 px shorter: one control height of 28 px (the tallest was 32); #762: the info line is in the status bar, its own row (26 px) is gone




def test_the_info_line_shares_the_status_bar_and_shows_the_hit(host_app, make_project):
    """Finding 5: the info line of a selected hit sits in the status bar row at 1000 px, fully visible, with its fields in one row and a message that keeps room."""
    from test_host_page import analyzed
    host_app.set_viewport_size({"width": 1000, "height": HEIGHT})
    analyzed(host_app, make_project(tracks=FOUR, seconds=6.0))
    assert host_app.evaluate("() => document.querySelector('#infoLine').parentElement.id") == "statusbar"
    assert host_app.evaluate("() => document.querySelector('#ilFields').classList.contains('hidden')")   # false before the click
    host_app.evaluate("() => { S.sel = { track: S.order[0], index: 0 }; drawInfo(); }")
    host_app.wait_for_function("() => !document.querySelector('#ilFields').classList.contains('hidden')")
    host_app.evaluate("() => { document.querySelector('#progressWrap').classList.add('hidden'); setMsg('a message of the page'); }")   # a running job would hide the message
    host_app.wait_for_function("() => document.querySelector('#stMsg').getBoundingClientRect().width > 0")
    g = host_app.evaluate("""() => { const b = document.querySelector('#statusbar').getBoundingClientRect(), f = document.querySelector('#ilFields').getBoundingClientRect(),
      i = document.querySelector('#ilVel').getBoundingClientRect(), m = document.querySelector('#stMsg').getBoundingClientRect();
      return { barH: b.height, fTop: f.top - b.top, fBot: b.bottom - f.bottom, velInside: i.top >= b.top && i.bottom <= b.bottom, msgW: m.width, barR: b.right, fR: f.right }; }""")
    assert g["barH"] <= 30 and g["fTop"] >= 0 and g["fBot"] >= 0 and g["velInside"] and g["msgW"] >= 190, g
    host_app.set_viewport_size({"width": 1600, "height": 800})


def test_standalone_puts_the_info_line_in_the_status_bar_too(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))   # #762
    assert app.evaluate("() => document.querySelector('#infoLine').parentElement.id") == "statusbar"
