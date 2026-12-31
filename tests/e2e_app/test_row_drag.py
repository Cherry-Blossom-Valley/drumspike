"""#652 finding 8: making the last track taller by dragging its lower edge (host mode and standalone), with real pointer events of the page."""
import pytest

from app_support import open_project
from test_host_page import FOUR, host_open

TRACKS = FOUR + (("Tom 2", "tom", 47), ("Tom 3", "tom", 45))
SIX = tuple((n, r, k, [{"t": 1.0, "v": 100}]) for n, r, k in TRACKS)
MEASURE = """() => { const sc = document.getElementById('lanesScroll'), rows = [...sc.querySelectorAll('.track')].filter(r => r.offsetHeight > 0), last = rows[rows.length - 1],
  r = last.getBoundingClientRect(), s = sc.getBoundingClientRect(), h = last.querySelector('.tlanes .rowResize').getBoundingClientRect();
  return { wave: last.querySelector('canvas.wave').clientHeight, top: sc.scrollTop, max: sc.scrollHeight - sc.clientHeight, free: sc.clientHeight, edge: Math.round(r.bottom), scBottom: Math.round(s.bottom),
    handleY: Math.round(h.top + h.height / 2), n: rows.length, rowH: S.rowH[last.dataset.name] || null, lowered: sc.classList.contains('hostLowRows') }; }"""


def idle(page):
    page.wait_for_function("() => !FR.raf && FR.flags === 0")


def drag_last(page, dy, steps=8):
    """Press on the lower edge of the last row (scrolled into view first, as the user does), move down by dy in `steps`, release. Returns the scroll positions and the screen positions of the lower edge seen."""
    page.evaluate("() => { const sc = document.getElementById('lanesScroll'); sc.scrollTop = sc.scrollHeight; }")
    idle(page)
    before = page.evaluate(MEASURE)
    x = page.evaluate("() => { const rows = [...document.querySelectorAll('#lanesScroll .track')].filter(r => r.offsetHeight > 0); const b = rows[rows.length - 1].querySelector('.tlanes .rowResize').getBoundingClientRect(); return b.left + b.width / 2; }")
    y0 = before["handleY"]
    page.mouse.move(x, y0)
    page.mouse.down()
    tops, edges, waves = [], [before["edge"]], []
    for i in range(1, steps + 1):
        page.mouse.move(x, y0 + dy * i / steps)
        page.wait_for_timeout(60)
        m = page.evaluate(MEASURE)
        tops.append(m["top"]); edges.append(m["edge"]); waves.append(m["wave"])
    page.mouse.up()
    idle(page)
    return before, tops, edges, waves, page.evaluate(MEASURE)


def opened(request, make_project, mode, height, tracks):
    page = request.getfixturevalue("host_app" if mode == "host" else "app")
    page.set_viewport_size({"width": 1600, "height": height})
    (host_open if mode == "host" else open_project)(page, make_project(tracks=tracks, seconds=6.0))
    page.evaluate("() => { setRowHeights({}); setTrackHeight('small', false); }")
    page.wait_for_timeout(300)
    idle(page)
    return page


def restore(page):
    page.set_viewport_size({"width": 1600, "height": 800})
    page.evaluate("() => { setRowHeights({}); HT.waveFill = 0; setTrackHeight('medium', false); }")


# #999: under 420 px the rows of a DAW page are compact when they do not all fit, and a compact row has no border to drag
# (test_host_compact_rows.py). The DAW page is dragged in the lowest views that keep the full rows.
@pytest.mark.parametrize("mode,height", [("host", 500), ("host", 440), ("plain", 400), ("plain", 300)])
@pytest.mark.parametrize("dy", [40, 120])
def test_the_last_row_follows_the_pointer_and_the_list_scrolls_with_it(request, make_project, mode, height, dy):
    page = opened(request, make_project, mode, height, SIX)
    before, tops, edges, waves, after = drag_last(page, dy)
    step = dy / 8
    assert after["wave"] - before["wave"] == pytest.approx(dy, abs=2), (before, after)   # 1:1 with the pointer, and it stays after the release
    assert waves[-1] == after["wave"], "the release does not change the height"
    jumps = [abs(b - a) for a, b in zip([before["top"]] + tops, tops)]
    if before["lowered"]:   # #974: the first move ends the lowered rows; the rows above get their height back and the list scrolls by that much
        jumps = jumps[1:]
    assert max(abs(b - a) for a, b in zip(edges, edges[1:])) <= step + 2, (edges, step)   # the dragged edge never jumps on the screen
    assert max(jumps) <= step + 2, (jumps, step)   # the list scrolls with the drag, no jump
    assert after["edge"] <= after["scBottom"] + 1 and after["handleY"] <= after["scBottom"], after   # the lower edge is in view and can be grabbed again
    assert after["rowH"] is not None and abs(after["top"] - after["max"]) <= 7, after   # #655: 5 px of room under the last row (its grab zone), the edge stays at the lower border of the list
    restore(page)


@pytest.mark.parametrize("dy", [40, 120])
def test_a_filled_row_keeps_its_height_at_the_start_of_the_drag(request, make_project, dy):
    page = opened(request, make_project, "host", 600, FOUR[:2])
    page.wait_for_function("() => HT.waveFill > 56")
    before, _, _, waves, after = drag_last(page, dy)
    assert before["wave"] > 56 and abs(waves[0] - (before["wave"] + dy / 8)) <= 2, (before, waves)   # no jump from the fill to the Track Height at the first move
    assert after["wave"] - before["wave"] == pytest.approx(dy, abs=2), (before, after)
    restore(page)


# ---------------------------------------------------------------- #655 3: the grab zone of the lower edge reaches below the row

@pytest.mark.parametrize("mode", ["host", "plain"])
@pytest.mark.parametrize("offset", [1, 3, -2])
def test_a_drag_that_starts_just_below_or_above_the_lower_edge_of_the_last_row_makes_it_taller(request, make_project, mode, offset):
    page = opened(request, make_project, mode, 500, SIX)
    page.evaluate("() => { const sc = document.getElementById('lanesScroll'); sc.scrollTop = sc.scrollHeight; }")
    idle(page)
    before = page.evaluate(MEASURE)
    box = page.evaluate("() => { const rows = [...document.querySelectorAll('#lanesScroll .track')].filter(r => r.offsetHeight > 0), l = rows[rows.length - 1].querySelector('.tlanes').getBoundingClientRect(); return { x: l.left + l.width / 2, bottom: l.bottom }; }")
    y0 = box["bottom"] + offset   # the pixel rows of the lower border: below the row (+1, +3) and 2 px inside it (-2)
    assert y0 < before["scBottom"], "the point is inside the list"
    page.mouse.move(box["x"], y0)
    page.mouse.down()
    for i in range(1, 6):
        page.mouse.move(box["x"], y0 + 8 * i)
        page.wait_for_timeout(50)
    page.mouse.up()
    idle(page)
    after = page.evaluate(MEASURE)
    assert after["wave"] - before["wave"] == pytest.approx(40, abs=2), (before, after)
    restore(page)


@pytest.mark.parametrize("mode", ["host", "plain"])
def test_a_press_far_below_the_last_row_does_not_start_a_drag(request, make_project, mode):
    page = opened(request, make_project, mode, 500, SIX)
    page.evaluate("() => { const sc = document.getElementById('lanesScroll'); sc.scrollTop = sc.scrollHeight; }")
    idle(page)
    before = page.evaluate(MEASURE)
    box = page.evaluate("() => { const rows = [...document.querySelectorAll('#lanesScroll .track')].filter(r => r.offsetHeight > 0), l = rows[rows.length - 1].querySelector('.tlanes').getBoundingClientRect(); return { x: l.left + l.width / 2, bottom: l.bottom }; }")
    y0 = box["bottom"] + 4.8   # still in the 5 px below the row, outside the 4 px grab zone
    page.mouse.move(box["x"], y0)
    page.mouse.down()
    for i in range(1, 4):
        page.mouse.move(box["x"], y0 + 10 * i)
        page.wait_for_timeout(50)
    page.mouse.up()
    idle(page)
    assert page.evaluate(MEASURE)["wave"] == before["wave"]
    restore(page)
