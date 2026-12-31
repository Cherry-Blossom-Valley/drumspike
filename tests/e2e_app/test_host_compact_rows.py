"""#999 (DAW plugin page): in a low view (the dock of a DAW edit window) the rows are compact, so that many tracks show (host mode only).

The limit is HOST_COMPACT_H (420 px of view height). A compact row is one header line (name, state, handles) and two low lanes. It is a
display state only: the Track Height and the rows' own heights stay as the user set them, and come back above the limit."""
import pytest

from app_support import open_project, shot_dir
from layout_audit import audit, describe
from test_host_page import host_open
from test_host_row_fit import CLASH, DAW, settled

MANY = tuple((f"Track {i}", role, 36 + i) for i, role in enumerate(("kick", "snare", "tom", "tom", "tom", "hat", "cymbal") * 2))
COMPACT = "() => document.body.classList.contains('hostCompact')"
# the rows that show whole, and the state of the list (the headless browser draws no scroll bars: the bar's rule is read)
SEEN = """() => { const sc = document.getElementById('lanesScroll'), r = sc.getBoundingClientRect(), rows = [...sc.querySelectorAll('.track')];
  return { whole: rows.filter(e => e.getBoundingClientRect().top >= r.top - 0.5 && e.getBoundingClientRect().bottom <= r.top + sc.clientHeight + 0.5).length,
    rows: rows.map(e => e.offsetHeight), bar: getComputedStyle(sc, '::-webkit-scrollbar').width, scrolls: sc.scrollHeight > sc.clientHeight,
    names: [...sc.querySelectorAll('.tnm')].filter(e => e.scrollWidth > e.clientWidth || e.offsetWidth === 0).map(e => e.textContent),
    handles: [...sc.querySelectorAll('.rowResize, .rowEdge')].filter(e => e.getClientRects().length).length }; }"""


@pytest.fixture
def host(host_app):
    yield host_app
    host_app.set_viewport_size({"width": 1600, "height": 800})


def fourteen(page, folder, height):
    page.set_viewport_size({"width": 1600, "height": height})
    host_open(page, folder)
    return settled(page)


def resize(page, height):
    page.set_viewport_size({"width": 1600, "height": height})
    page.wait_for_function("h => innerHeight === h", arg=height)
    return settled(page)


def test_a_low_view_shows_at_least_six_of_fourteen_tracks(host, make_project):
    fourteen(host, make_project(tracks=MANY, seconds=6.0), 250)
    plain = host.evaluate(SEEN)
    assert plain["whole"] >= 6 and plain["names"] == [], plain
    host.evaluate(DAW)   # the handles of the DAW and two state strips, one with Retry
    g = settled(host)
    seen = host.evaluate(SEEN)
    assert seen["whole"] >= 6, seen
    assert all(26 <= h <= 30 for h in seen["rows"]), seen
    assert seen["scrolls"] and seen["bar"] == "8px", "the list scrolls, and has a thin bar of its own"
    assert seen["handles"] == 0, seen   # a long DAW name ends in an ellipsis with its full text as tooltip: the audit checks that
    assert g["store"][:6] == g["wave"][:6], "the canvases in view have the new size"
    narrow = host.evaluate("() => Math.min(...[...document.querySelectorAll('#lanesScroll .tnm')].map(e => e.getBoundingClientRect().width))")
    assert narrow >= 60, "every header keeps room for its name, also next to a state with Retry"
    res = audit(host, root="#lanesScroll")
    host.screenshot(path=str(shot_dir("compact-1600x250.png")))
    host.evaluate("() => { document.getElementById('lanesScroll').scrollTop = 1e6; }")
    assert host.evaluate("() => document.getElementById('lanesScroll').scrollTop") > 100
    assert res["checked"] > 8 and not res["findings"], describe(res)
    assert host.evaluate(CLASH) == []


def test_above_the_limit_the_heights_are_as_before_and_own_heights_are_kept(host, make_project):
    before = fourteen(host, make_project(tracks=MANY, seconds=6.0), 700)
    assert set(before["wave"]) == {120} and set(before["spike"]) == {34}, before   # Medium, as without this rule
    host.evaluate("n => { setRowHeights({ [n]: 1.5 }); rowHeightsSave(); }", MANY[0][0])
    own = settled(host)
    assert own["wave"][0] == 180, own
    low = resize(host, 250)
    assert host.evaluate(COMPACT) and len(set(low["rows"])) == 1 and low["rows"][0] <= 30, low
    assert host.evaluate("() => S.rowH") == {MANY[0][0]: 1.5}
    assert host.evaluate("async () => (await B.rowHeightsGet(S.sid)).heights") == {MANY[0][0]: 1.5}
    back = resize(host, 700)
    assert not host.evaluate(COMPACT)
    assert (back["wave"], back["spike"], back["rows"]) == (own["wave"], own["spike"], own["rows"]), back


def test_a_new_track_height_in_a_low_view_stays_compact_and_shows_above_the_limit(host, make_project):
    low = fourteen(host, make_project(tracks=MANY, seconds=6.0), 300)
    assert host.evaluate(COMPACT), low
    host.evaluate("() => setTrackHeight('large', false)")
    host.wait_for_function(COMPACT)
    assert settled(host)["rows"] == low["rows"]
    assert set(resize(host, 700)["wave"]) == {240}


def test_the_standalone_page_has_no_compact_rows(app, make_project):
    app.set_viewport_size({"width": 1600, "height": 250})
    open_project(app, make_project(tracks=MANY, seconds=6.0))
    g = settled(app)
    assert app.evaluate("() => innerHeight < HOST_COMPACT_H"), "the view is under the limit of the DAW page"
    assert not app.evaluate(COMPACT) and set(g["wave"]) == {120} and set(g["spike"]) == {34}, g
    app.set_viewport_size({"width": 1600, "height": 800})
