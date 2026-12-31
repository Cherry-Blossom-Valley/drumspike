"""#829: a selected hit selects its track, so the Inspector never shows another track than the hit.

A click on a hit (also of a box selection and of a follower), the steps Tab, N, D, Y and the buttons of the review all move the
selected track to the track of the hit; a click never scrolls, a step scrolls the row into view. Each test checks the STATE after
the gesture: the selected track (S.selTrack and the marked row), the Inspector (INS.name) and the track of the selected hit
name the same track. Standalone and host mode."""
import pytest

from app_support import invoke, open_project, wait_until
from test_follow_strip import IDLE
from test_host_page import FOUR, host_open
from test_menus import with_hits
from test_modifier_cursors import spike_xy
from test_review_queue import build, press_and_wait

KICK = [1.0, 2.0, 3.0]
SNARE = [1.5, 2.5]
TOM = [4.0]


def state(app):
    return app.evaluate("""() => ({ selTrack: S.selTrack, ins: INS.name, hit: S.sel ? S.sel.track : null,
      row: (document.querySelector('.track.selTrack') || { dataset: {} }).dataset.name || null, playhead: S.playhead })""")


def agree(app, track):
    st = state(app)
    assert st["selTrack"] == st["ins"] == st["row"] == track, st
    return st


@pytest.fixture(params=["standalone", "host"])
def project(request, make_project):
    app = request.getfixturevalue("app" if request.param == "standalone" else "host_app")
    folder = make_project(tracks=FOUR[:3], seconds=8.0)
    if request.param == "standalone":
        sid = open_project(app, folder)
    else:
        host_open(app, folder)
        sid = app.evaluate("() => S.sid")
    with_hits(app, sid, {"Kick In": KICK, "Snare Top": SNARE, "Tom 1": TOM})
    app.evaluate("() => { S.playhead = 0.1; setView(0, 8); setSelTrack('Kick In'); }")
    app.wait_for_function(IDLE)
    return app


def click(app, track, t):
    app.mouse.click(*spike_xy(app, track, t))
    app.wait_for_function(IDLE)


def test_a_click_on_a_hit_selects_its_track_in_every_state(project):
    app = project
    agree(app, "Kick In")
    click(app, "Snare Top", 1.5)                       # a hit of another track
    agree(app, "Snare Top")
    assert state(app)["hit"] == "Snare Top"
    click(app, "Snare Top", 2.5)                       # a hit of the same track
    agree(app, "Snare Top")
    click(app, "Tom 1", 6.5)                           # an empty place: the playhead moves, the selection stays as it was
    st = state(app)
    assert st["selTrack"] == st["ins"] == st["hit"] == "Snare Top", st
    click(app, "Kick In", 2.0)
    agree(app, "Kick In")


def test_a_click_makes_one_redraw_of_the_inspector_and_a_drag_still_moves_with_one_undo_step(project):
    app = project
    app.evaluate("() => { window.__sync = 0; const f = syncInspector; syncInspector = (...a) => { window.__sync++; return f(...a); }; }")
    click(app, "Snare Top", 1.5)
    n = app.evaluate("() => window.__sync")
    assert 1 <= n <= 2, n                               # setSelTrack: one sync for the track, none more for the click itself
    u0 = app.evaluate("() => S.undo.length")
    x0, y0 = spike_xy(app, "Tom 1", 4.0)
    x1, _ = spike_xy(app, "Tom 1", 4.5)
    app.mouse.move(x0, y0)
    app.mouse.down()
    app.wait_for_function(IDLE)
    down = app.evaluate("() => window.__sync")
    app.mouse.move(x1, y0, steps=8)
    assert app.evaluate("() => window.__sync") == down, "the moves of a drag redraw the Inspector"
    app.mouse.up()
    app.wait_for_function(IDLE)
    wait_until(lambda: app.evaluate("() => S.undo.length") == u0 + 1, msg="one undo step for the drag")
    agree(app, "Tom 1")
    assert abs(app.evaluate("() => S.events['Tom 1'][0].t") - 4.5) < 0.02


def test_next_hit_on_all_tracks_selects_the_track_and_steps_the_same_hits_as_before(project):
    app = project
    app.evaluate("() => { S.playhead = 0.1; S.sel = null; }")
    seen = []
    for _ in range(6):
        app.keyboard.press("n")                         # Next Hit on All Tracks
        app.wait_for_function(IDLE)
        st = state(app)
        agree(app, st["hit"])
        seen.append((st["hit"], round(st["playhead"], 3)))
    assert seen == [("Kick In", 1.0), ("Snare Top", 1.5), ("Kick In", 2.0), ("Snare Top", 2.5), ("Kick In", 3.0), ("Tom 1", 4.0)], seen
    # the step over the last hit of a track to another track, and back with Shift+N
    app.keyboard.press("Shift+N")
    app.wait_for_function(IDLE)
    assert agree(app, "Kick In")["playhead"] == 3.0
    # Tab keeps to the selected track (as before)
    app.evaluate("() => { S.playhead = 0.1; S.sel = null; }")
    app.keyboard.press("Tab")
    app.keyboard.press("Tab")
    app.wait_for_function(IDLE)
    assert agree(app, "Kick In")["playhead"] == 2.0


def test_a_step_scrolls_the_row_into_view_and_a_click_does_not(project):
    app = project
    # #889: the rows of a DAW page fill the panel and are short in a low window, so Tom 1 was in view there once the layout had settled;
    # a taller Snare Top row (the user's drag of a row) holds it out of view in both modes
    # #999: under 420 px the rows of a DAW page are compact and all in view, so the DAW page gets the lowest view that keeps the full rows,
    # and a second taller row
    host = app.evaluate("() => hostMode()")
    low = 440 if host else 300
    app.evaluate("h => setRowHeights(h)", {"Kick In": 3, "Snare Top": 3} if host else {"Snare Top": 3})
    app.set_viewport_size({"width": 1280, "height": low})
    # the layout of the low window is settled when the observer measured the lanes at their size (false until then)
    app.wait_for_function("h => innerHeight === h && GEO.scH === document.getElementById('lanesScroll').clientHeight && GEO.scH < h", arg=low)
    app.evaluate("() => { document.getElementById('lanesScroll').scrollTop = 0; }")
    app.wait_for_function(IDLE)
    # the row is in view when its top is inside the lanes area (a row taller than the area shows its top, as for the DAW selection)
    top_in = """n => { const r = document.querySelector(`.track[data-name="${n}"]`).getBoundingClientRect(), c = document.getElementById('lanesScroll').getBoundingClientRect();
      return r.top >= c.top - 1 && r.top < c.bottom - 1; }"""
    top = "() => document.getElementById('lanesScroll').scrollTop"
    assert not app.evaluate(top_in, "Tom 1"), "the test needs Tom 1 out of view"
    # a click never scrolls: the click on a hit of Kick In (its row is in view) keeps the scroll position
    click(app, "Kick In", 2.0)
    assert app.evaluate(top) == 0
    app.evaluate("() => { S.playhead = 3.5; S.sel = null; }")
    app.keyboard.press("n")                              # the next hit is the one of Tom 1
    app.wait_for_function(IDLE)
    agree(app, "Tom 1")
    assert app.evaluate(top_in, "Tom 1"), "the row of the hit is not in view"
    app.set_viewport_size({"width": 1280, "height": 800})


def test_the_review_steps_select_the_track_of_the_doubtful_hit(app, make_project, tmp_path):
    open_project(app, build(make_project, tmp_path))
    app.evaluate("() => setSelTrack(S.order[S.order.length - 1])")
    for k in (1, 2, 3):
        press_and_wait(app, "d", f"doubtful hit {k} of 10")
        st = state(app)
        assert st["selTrack"] == st["ins"] == st["row"] == st["hit"], st
    press_and_wait(app, "Shift+d", "doubtful hit 2 of 10")
    st = state(app)
    assert st["selTrack"] == st["ins"] == st["row"] == st["hit"], st
