"""#795: the page lists the tracks in the order of the DAW tracks, and in a DAW the page has no control that changes the order.

The plugin sorts the list `order` of its answers of `tracks_get` and `project_get` by the DAW track order and tells the page to reload
its project when a DAW track moves (the Rust side is tested in plugins/ara and by the stage `editor-order`). Here the page: it lists
the tracks in the order of an answer, a row drag in host mode changes nothing and asks the plugin for nothing, and the standalone app
keeps its row drag. The layout audit passes on the reordered page."""
from layout_audit import arm, audit, describe
from test_host_page import FOUR, analyzed
from test_layout_no_cut import settle


def row_names(page):
    return page.evaluate("() => [...document.querySelectorAll('.track')].map(r => r.dataset.name)")


def drag_first_header_down(page):
    """A real mouse drag of the first header to the lower half of the last row (the rows slip when it crosses their middle)."""
    heads = page.locator(".track .thead")
    box, last = heads.first.bounding_box(), heads.last.bounding_box()
    x, y = box["x"] + 40, box["y"] + 20
    page.mouse.move(x, y)
    page.mouse.down()
    page.mouse.move(x, last["y"] + last["height"] - 4, steps=12)
    page.mouse.up()


def test_the_page_lists_the_tracks_in_the_order_the_plugin_answers_and_a_header_drag_changes_nothing(host_app, make_project):
    analyzed(host_app, make_project(tracks=FOUR, seconds=6.0))
    keys = host_app.evaluate("() => S.order.slice()")
    want = [keys[2], keys[0], keys[3], keys[1]]   # the DAW tracks in another order than the tracks of the document
    # the plugin answers `tracks_get` with `order` sorted by the DAW track order, then tells the page to reload
    host_app.evaluate("""want => { const get = B.tracks.bind(B); B.tracks = async sid => ({ ...(await get(sid)), order: want }); }""", want)
    host_app.evaluate("() => loadProject()")
    host_app.wait_for_function("() => S.loaded > 0 && !FR.raf && FR.flags === 0")
    assert host_app.evaluate("() => S.order") == want
    assert row_names(host_app) == want, "the rows are drawn in the order of the DAW tracks"
    settle(host_app)
    arm(host_app)
    res = audit(host_app)
    assert res["checked"] >= 8 and res["findings"] == [], describe(res)
    # one owner of the order: the header says nothing about dragging and a drag changes no order and asks for none
    assert "Drag: reorder" not in host_app.locator(".track .thead").first.get_attribute("title")
    host_app.evaluate("() => { S.sel = null; LN.sel = null; }")
    n_before = len(host_app.invokes)
    drag_first_header_down(host_app)
    assert host_app.evaluate("() => S.order") == want
    assert row_names(host_app) == want
    assert not [c for c in host_app.invokes[n_before:] if c == "tracks_reorder"], "the page never asks for a new order in host mode"
    assert host_app.evaluate("() => headerDragged") is False


def test_the_standalone_page_keeps_the_row_drag(app, make_project):
    from app_support import open_project
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    assert app.evaluate("() => hostMode()") is False
    before = app.evaluate("() => S.order.slice()")
    assert "Drag: reorder" in app.locator(".track .thead").first.get_attribute("title")
    drag_first_header_down(app)
    after = app.evaluate("() => S.order.slice()")
    assert after != before and sorted(after) == sorted(before), (before, after)
    assert row_names(app) == after
    assert "tracks_reorder" in app.invokes
