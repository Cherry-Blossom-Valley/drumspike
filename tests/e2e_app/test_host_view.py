"""#983 (DAW plugin): the view (zoom, scroll) survives closing the plugin window.

A closed and opened plugin window is a new load of the page, so the tests reload it. The page stores the view of a document only in host mode and
only after a change; another document starts with the default view."""
from test_host_page import host_open

# more rows than the window shows, so the lanes scroll
TRACKS = tuple((f"Mic {i:02d}", "kick", 36) for i in range(12))
STORED = "async () => (await B.appSettingsGet()).host_view ?? null"
VIEW = "() => [S.view.t0, S.view.t1, document.getElementById('lanesScroll').scrollTop]"


def reopen(page):
    page.reload()
    page.wait_for_function("() => typeof S !== 'undefined' && S.loaded > 0 && S.order.length > 0")


def move(page):
    """Zoom and scroll, and wait until the page has stored it."""
    page.wait_for_function("() => HV.sid === S.sid")   # the page has read what is stored for this project
    page.evaluate("() => { setView(3.25, 7.5); document.getElementById('lanesScroll').scrollTop = 120; }")
    view = page.evaluate(VIEW)
    assert view == [3.25, 7.5, 120], "the lanes must be able to scroll, else the test sees nothing"
    for _ in range(100):   # a wait_for_function does not await an async predicate: poll here
        v = page.evaluate(STORED)
        if v and [v["t0"], v["t1"], v["top"]] == view:
            return view
        page.wait_for_timeout(50)
    raise AssertionError(f"the view was not stored: {page.evaluate(STORED)}")


def test_the_view_is_the_same_after_the_window_opens_again(host_app, make_project):
    host_open(host_app, make_project(tracks=TRACKS, seconds=20.0))
    view = move(host_app)
    reopen(host_app)
    host_app.wait_for_function("v => S.view.t0 === v[0] && S.view.t1 === v[1] && document.getElementById('lanesScroll').scrollTop === v[2]", arg=view)


def test_another_document_starts_with_the_default_view(host_app, make_project):
    host_open(host_app, make_project(tracks=TRACKS, seconds=20.0))
    move(host_app)
    host_open(host_app, make_project(tracks=TRACKS, seconds=20.0))
    reopen(host_app)
    host_app.wait_for_function("() => HV.sid === S.sid")
    assert host_app.evaluate("() => [S.view.t0, S.view.t1]") == [0, 20]
    assert host_app.evaluate(STORED)["t0"] == 3.25, "a default view is not stored"


def test_the_standalone_page_neither_stores_nor_restores_a_view(app, make_project):
    host_open(app, make_project(tracks=TRACKS, seconds=20.0))
    # a stored view of this very project, as the plugin would have written it
    planted = app.evaluate("""async () => { const v = { doc: (await B.projectGet(S.sid)).folder, t0: 3.25, t1: 7.5, top: 120 };
      await B.appSettingsSet('host_view', v); return v; }""")
    reopen(app)
    assert app.evaluate("() => [S.view.t0, S.view.t1]") == [0, 20]
    app.evaluate("() => setView(1, 2)")
    app.wait_for_timeout(900)   # three periods of the store of the host mode
    assert app.evaluate(STORED) == planted
    app.evaluate("() => B.appSettingsSet('host_view', null)")


def test_a_view_past_the_loaded_timeline_comes_when_the_daw_rows_arrive(host_app, make_project):
    """In a DAW the timeline is the song: it gets its length when the rows arrive, after the first load of the project."""
    host_open(host_app, make_project(tracks=TRACKS, seconds=20.0))
    host_app.wait_for_function("() => HV.sid === S.sid")
    host_app.evaluate("""async () => { await B.appSettingsSet('host_view', { doc: HV.doc, t0: 30, t1: 34, top: 0 }); HV.sid = null; await HV.tick(); }""")
    assert host_app.evaluate("() => [S.view.t0, S.view.t1]") == [16, 20], "the timeline ends at 20 s for now"
    host_app.wait_for_timeout(700)
    assert host_app.evaluate(STORED)["t0"] == 30, "the cut view does not replace the stored one"
    host_app.evaluate("""() => { const n = S.order[0];
      HT.take({ doc: 'd', gen: 1, rows: [{ id: 'r', name: n, srcs: [n], clips: [{ src: n, a: 0, b: 20, s: 20, k: 1 }] }] }); }""")
    host_app.wait_for_function("() => S.view.t0 === 30 && S.view.t1 === 34")
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.rebuild(); HT.paint(); }")
