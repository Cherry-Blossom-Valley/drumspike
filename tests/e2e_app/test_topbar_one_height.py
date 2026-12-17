"""#735: every button and the Zoom select of the top bar have one height, in the standalone page and in the host page, at 1000 and 1890 px wide."""
import pytest

from test_host_page import FOUR, host_open
from app_support import open_project

HEIGHT = 400
WIDTHS = [1000, 1890]
CONTROL_H = 28

# the visible buttons and selects of the top bar (a control that the mode hides has no offsetParent)
HEIGHTS = """() => [...document.querySelectorAll('#topbar button, #topbar select, #topbar label.btn')]
  .filter(e => e.offsetParent !== null)
  .map(e => [e.id || e.className, +e.getBoundingClientRect().height.toFixed(2)])"""


def settle(page, width):
    page.set_viewport_size({"width": width, "height": HEIGHT})
    page.wait_for_function("w => innerWidth === w", arg=width)
    page.wait_for_function("() => !FR.raf && FR.flags === 0 && GEO.editorW === document.querySelector('#editor').clientWidth")
    return page.evaluate(HEIGHTS)


def check(rows):
    assert len(rows) >= 5, rows   # the audit sees the real controls, not an empty list
    assert {h for _, h in rows} == {CONTROL_H}, rows


@pytest.mark.parametrize("width", WIDTHS)
def test_standalone_top_bar_controls_have_one_height(app, make_project, width):
    app.set_viewport_size({"width": 1890, "height": HEIGHT})
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    rows = settle(app, width)
    assert any("zoomSel" in n or n == "zoomSel" for n, _ in rows), rows   # the Zoom select is part of the check
    check(rows)
    app.set_viewport_size({"width": 1600, "height": 800})


@pytest.mark.parametrize("width", WIDTHS)
def test_host_top_bar_controls_have_one_height(host_app, make_project, width):
    host_app.set_viewport_size({"width": 1890, "height": HEIGHT})
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    check(settle(host_app, width))
    host_app.set_viewport_size({"width": 1600, "height": 800})
