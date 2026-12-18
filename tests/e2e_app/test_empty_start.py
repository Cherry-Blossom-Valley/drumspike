"""#759 (audit 2026-12, finding 2): with no project open the standalone page shows only the empty state.

The counter, ruler, overview, playhead and info line have nothing to act on, so they are hidden. The recent list shows the names
without the folder path (the path is the tooltip). "Open Recent" and "Clear Recent" are one small row. The DAW plugin page
(host mode) stays as it was. Pictures: test-shots/759-<tag>-<w>x<h>.png (DS_SHOT_TAG, default "after")."""
import os
from pathlib import Path

import pytest

from app_support import ROOT, open_project
from layout_audit import arm, audit, describe
from test_menus import empty_page

SIZES = [(1316, 680), (1000, 560)]
CHROME = ["#rulerRow", "#overviewWrap", ".timebox", "#playheadOverlay", "#infoLine"]


@pytest.fixture
def start(app, make_project):
    """The empty start screen with two recent projects."""
    for _ in range(2):
        open_project(app, make_project())
    empty_page(app)
    app.wait_for_selector("#esRecentList .sbRecent")
    return app


def visible(page, sel):
    return page.evaluate("""s => { const e = document.querySelector(s); if (!e) return false;
      const r = e.getBoundingClientRect(); return getComputedStyle(e).display !== 'none' && getComputedStyle(e).visibility !== 'hidden' && r.width > 0 && r.height > 0; }""", sel)


@pytest.mark.parametrize("wh", SIZES, ids=lambda s: f"{s[0]}x{s[1]}")
def test_pictures_and_layout_audit_of_the_empty_start(start, wh):
    start.set_viewport_size({"width": wh[0], "height": wh[1]})
    start.wait_for_timeout(250)
    shots = ROOT / "test-shots"
    shots.mkdir(exist_ok=True)
    start.screenshot(path=str(shots / f"759-{os.environ.get('DS_SHOT_TAG', 'after')}-{wh[0]}x{wh[1]}.png"))
    arm(start)
    res = audit(start)
    assert res["checked"] >= 5, res["checked"]
    assert res["findings"] == [], describe(res)


def test_only_the_empty_state_shows_with_no_project(start):
    for sel in CHROME:
        assert not visible(start, sel), sel
    assert visible(start, ".empty-state.noProject")


def test_the_chrome_returns_with_a_project(app, make_project):
    open_project(app, make_project())
    for sel in ["#rulerRow", "#overviewWrap", ".timebox"]:
        assert visible(app, sel), sel
    assert not app.evaluate("() => document.body.classList.contains('noProj')")


def test_recent_names_have_no_path_line_and_the_path_is_the_tooltip(start):
    rows = start.locator("#esRecentList .sbRecent")
    assert rows.count() >= 1
    assert start.locator("#esRecentList .sbProjSub").count() == 0
    for i in range(rows.count()):
        folder = rows.nth(i).get_attribute("title")
        assert folder and "/" in folder
        assert folder not in rows.nth(i).inner_text()


def test_open_recent_and_clear_recent_are_one_small_row(start):
    head = start.locator("#esRecentHead")
    assert head.count() == 1
    assert head.locator(".ptitle").inner_text().strip().lower() == "open recent"
    clear = head.locator("#esRecentClear")
    assert clear.is_visible()
    a, b = head.locator(".ptitle").bounding_box(), clear.bounding_box()
    assert abs((a["y"] + a["height"] / 2) - (b["y"] + b["height"] / 2)) < 6   # one row
    assert b["height"] <= 24
    lst = start.locator("#esRecentList").bounding_box()
    assert b["y"] + b["height"] <= lst["y"]   # the row is above the list


def test_the_host_page_keeps_the_empty_state_as_on_main(host_app):
    assert not host_app.evaluate("() => document.body.classList.contains('noProj')")
    assert host_app.locator("#esNew, #esOpen, #esRecentClear").count() == 0


def test_the_status_bar_is_empty_on_the_empty_start(app, make_project):
    open_project(app, make_project())
    app.evaluate("() => setMsg('Opened Song 1')")
    empty_page(app)
    assert app.locator("#stMsg").text_content() == ""
    assert app.locator("#stMsg").get_attribute("title") in ("", None)


def test_a_histogram_request_that_outlives_its_project_says_nothing_and_none_starts_without_one(app, make_project):
    open_project(app, make_project())
    app.evaluate("""() => { window.__hg = 0; window.__hgOrig = B.histograms; setInspector(true, false);
      S.selTrack = S.order[0]; if (HG.name == null) HG.name = S.order[0];
      B.histograms = () => { window.__hg++; return new Promise((_, rej) => setTimeout(() => rej(new Error('no such project')), 400)); }; }""")
    app.evaluate("() => { hgLoad(); }")   # in flight ...
    empty_page(app)                        # ... when the project closes
    app.wait_for_timeout(700)
    assert app.evaluate("() => window.__hg") == 1
    assert "histograms" not in app.locator("#stMsg").text_content()
    assert app.locator("#stMsg").text_content() == ""
    app.evaluate("() => { hgLoad(); }")   # no project: no request
    app.wait_for_timeout(100)
    assert app.evaluate("() => window.__hg") == 1
    app.evaluate("() => { B.histograms = window.__hgOrig; }")
