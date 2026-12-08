"""#644 findings 4 and 5: the fixed rows of the page in a low DAW panel (host mode only).

A DAW editor panel is low and wide (about 1890 x 400). The top bar with the drag handles and the blue drop hint must stay one row down to 1000 px
wide, the hint stays visible, the handles stay 24 px high, and the three fixed rows (top bar, info line, status bar) take at most 70 px. The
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
  const hint = document.querySelector('#dlvHint'), hr = hint ? hint.getBoundingClientRect() : null;
  return { top: h('#topbar'), info: document.querySelector('#statusbar #infoLine') ? 0 : h('#infoLine'), status: h('#statusbar'), handles: hs, rows: new Set(kids.map(r => Math.round(r.top + r.height / 2))).size,
    hint: hr ? { w: hr.width, h: hr.height, in: hr.left >= 0 && hr.right <= innerWidth, shown: getComputedStyle(hint).display !== 'none' && hr.width > 0 } : null,
    scrollW: document.documentElement.scrollWidth, innerW: innerWidth }; }"""


@pytest.fixture
def chrome(host_app, make_project):
    host_app.set_viewport_size({"width": 1890, "height": HEIGHT})
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("p => DLV.take(p)", payload())
    host_app.wait_for_function("() => document.querySelector('#dlvHint') && document.querySelectorAll('#dlvBar .dlvH').length === 4")
    yield host_app
    host_app.set_viewport_size({"width": 1600, "height": 800})


def measure(page, width):
    if page.evaluate("() => innerWidth") != width:   # the wait is false before the resize
        page.set_viewport_size({"width": width, "height": HEIGHT})
        page.wait_for_function("w => innerWidth === w", arg=width)
    page.wait_for_function("() => !FR.raf && FR.flags === 0")
    return page.evaluate(MEASURE)


@pytest.mark.parametrize("width", WIDTHS)
def test_the_top_bar_is_one_row_with_the_hint_and_big_handles(chrome, width):
    m = measure(chrome, width)
    print("MEASURE", width, m)
    assert len(m["handles"]) == 4 and min(m["handles"]) >= 24, m
    assert m["hint"] and m["hint"]["shown"] and m["hint"]["in"], m
    assert chrome.inner_text("#dlvHint") == "Drop at the start of the session, not at the clip"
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
STANDALONE = {1000: (84.5, 26, 26.390625), 1100: (84.5, 26, 26.390625), 1500: (49, 26, 26.390625), 1890: (49, 26, 26.390625)}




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


def test_standalone_keeps_the_info_line_in_its_own_row(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    assert app.evaluate("() => document.querySelector('#infoLine').parentElement === document.body") is True
