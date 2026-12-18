"""#698: a box (rubber band) over the hit lanes selects several hits, also across tracks; Shift-click adds or removes one hit.

The gesture is Shift + drag in a spike lane (a plain drag there still pans, a drag in a wave lane still selects a time range).
Delete, the nudge keys and a stalk drag of the velocity lane act on the whole set; each is ONE undo step, and one undo gives the
document back byte-identical (project_clean_check, the file content without the save stamp)."""
import json
from pathlib import Path

import pytest

from app_support import edits_done, invoke, open_project, wait_until
from helpers import SR
from test_follow_strip import IDLE
from test_host_page import FOUR, host_open
from test_menus import with_hits
from test_modifier_cursors import spike_xy
from test_tempo_map import js  # noqa: F401
from test_velocity_lane import vel_xy

KICK = [1.0, 2.0, 3.0, 6.0]       # 3 hits inside the box, one outside
SNARE = [1.5, 2.5, 5.0]           # 2 hits inside, one outside
BOX = (0.8, 3.2)


def doc_normalized(folder):
    doc = json.loads(next(Path(folder).glob("*.drumspike")).read_text())
    doc.pop("modified", None)
    return json.dumps(doc, sort_keys=True, separators=(",", ":"))


def samples(page, sid, name):
    return sorted(round(e["t"] * SR) for e in invoke(page, "events_get", sid=sid, name=name)["events"])


def drag_box(app, a, b, shift=True):
    """Shift + drag from (x, y) to (x, y) in client coordinates."""
    if shift:
        app.keyboard.down("Shift")
    app.mouse.move(*a)
    app.mouse.down()
    app.mouse.move(*b, steps=6)
    app.mouse.up()
    if shift:
        app.keyboard.up("Shift")
    app.wait_for_function(IDLE)


def box_over(app, t0=BOX[0], t1=BOX[1], first="Kick In", last="Snare Top"):
    x0, y0 = spike_xy(app, first, t0)
    x1, y1 = spike_xy(app, last, t1)
    return (x0, y0), (x1, y1)


def set_state(app):
    return app.evaluate("""() => ({ n: hsetCount(), tracks: [...HSET.m].map(([s, ids]) => [s, ids.size]), sel: S.sel, ln: LN.sel, st: document.getElementById('stSel').textContent })""")


@pytest.fixture
def project(app, make_project):
    folder = make_project(seconds=8.0)
    sid = open_project(app, folder)
    with_hits(app, sid, {"Kick In": KICK, "Snare Top": SNARE})
    app.evaluate("() => { S.playhead = 0.1; setView(0, 8); }")
    app.wait_for_function(IDLE)
    invoke(app, "project_save", sid=sid)
    return app, sid, Path(folder)


def test_a_box_selects_the_hits_of_two_tracks_and_delete_is_one_undo_step(project):
    app, sid, folder = project
    drag_box(app, *box_over(app))
    st = set_state(app)
    assert st["n"] == 5 and sorted(st["tracks"]) == [["Kick In", 3], ["Snare Top", 2]], st      # 5 hits on 2 tracks
    assert st["st"] == "5 hits on 2 tracks" and st["ln"] is None and st["sel"] is not None      # the status line counts; S.sel is the primary hit
    assert app.evaluate("() => !document.getElementById('hitBox')")                              # the box element is gone after the drag
    content0 = doc_normalized(folder)
    u0 = js(app, "() => S.undo.length")
    app.keyboard.press("Delete")
    edits_done(app)
    wait_until(lambda: js(app, "() => S.undo.length") == u0 + 1, msg="one undo step for five hits")
    assert samples(app, sid, "Kick In") == [round(6.0 * SR)] and samples(app, sid, "Snare Top") == [round(5.0 * SR)]
    top = js(app, "() => S.undo[S.undo.length - 1]")
    assert top["type"] == "group" and sorted(len(s["list"]) for s in top["steps"]) == [2, 3] and top["label"] == "Delete 5 Hits"
    assert set_state(app)["n"] == 0                                                              # the set is spent
    app.keyboard.press("Z")                                                                      # one undo
    edits_done(app)
    wait_until(lambda: samples(app, sid, "Kick In") == [round(t * SR) for t in KICK] and samples(app, sid, "Snare Top") == [round(t * SR) for t in SNARE], msg="undo restores all five")
    assert js(app, "() => S.undo.length") == u0
    assert invoke(app, "project_clean_check", sid=sid)["dirty"] is False
    invoke(app, "project_save", sid=sid)
    assert doc_normalized(folder) == content0                                                    # byte-identical (without the save stamp)
    app.keyboard.press("Shift+Z")                                                                # the redo deletes the five again, one step
    edits_done(app)
    wait_until(lambda: samples(app, sid, "Kick In") == [round(6.0 * SR)], msg="the redo deletes them")
    assert js(app, "() => S.undo.length") == u0 + 1


def test_the_nudge_keys_move_the_set_in_one_undo_step(project):
    app, sid, _ = project
    drag_box(app, *box_over(app))
    u0 = js(app, "() => S.undo.length")
    app.keyboard.press(".")                                                                      # nudge later by 1 sample
    edits_done(app)
    want_k = sorted([round(t * SR) + 1 for t in KICK[:3]] + [round(6.0 * SR)])
    wait_until(lambda: samples(app, sid, "Kick In") == want_k, msg="the Kick In hits of the set moved")
    assert samples(app, sid, "Snare Top") == sorted([round(t * SR) + 1 for t in SNARE[:2]] + [round(5.0 * SR)])
    wait_until(lambda: js(app, "() => S.undo.length") == u0 + 1, msg="one step")
    assert js(app, "() => S.undo[S.undo.length - 1].type") == "group"
    assert set_state(app)["n"] == 5                                                              # the set stays: a second nudge moves the same hits
    app.keyboard.press(".")
    edits_done(app)
    wait_until(lambda: samples(app, sid, "Kick In") == sorted([round(t * SR) + 2 for t in KICK[:3]] + [round(6.0 * SR)]), msg="the second nudge")
    app.keyboard.press("Z"); edits_done(app); app.keyboard.press("Z"); edits_done(app)
    wait_until(lambda: samples(app, sid, "Kick In") == [round(t * SR) for t in KICK], msg="two undos bring them back")
    assert samples(app, sid, "Snare Top") == [round(t * SR) for t in SNARE]


def test_a_stalk_drag_scales_the_set_on_both_tracks_in_one_undo_step(project):
    app, sid, _ = project
    app.evaluate("() => { if (!VL.on) vlToggle(); }")
    app.wait_for_function(IDLE)
    drag_box(app, *box_over(app))
    assert set_state(app)["n"] == 5
    u0 = js(app, "() => S.undo.length")
    x, y = vel_xy(app, "Kick In", 2.0, 0.5)
    app.mouse.move(x, y)
    app.mouse.down()
    app.mouse.move(x, y - 30, steps=4)
    app.mouse.up()
    edits_done(app)
    wait_until(lambda: js(app, "() => S.undo.length") == u0 + 1, msg="one gesture, one step")
    top = js(app, "() => S.undo[S.undo.length - 1]")
    assert top["type"] == "group" and sorted(s["track"] for s in top["steps"]) == ["Kick In", "Snare Top"]
    vk = [e["v"] for e in invoke(app, "events_get", sid=sid, name="Kick In")["events"]]
    vs = [e["v"] for e in invoke(app, "events_get", sid=sid, name="Snare Top")["events"]]
    assert vk[:3] != [90, 90, 90] and vs[:2] != [90, 90] and vk[3] == 90 and vs[2] == 90, (vk, vs)   # the set moved, the two hits outside did not
    app.keyboard.press("Z")
    edits_done(app)
    wait_until(lambda: [e["v"] for e in invoke(app, "events_get", sid=sid, name="Kick In")["events"]] == [90] * 4
               and [e["v"] for e in invoke(app, "events_get", sid=sid, name="Snare Top")["events"]] == [90] * 3, msg="one undo restores both tracks")


def test_shift_click_adds_and_removes_one_hit_and_other_gestures_keep_their_meaning(project):
    app, sid, _ = project
    # a plain click selects one hit; Shift-click on another adds it (a set of two); Shift-click again removes it
    x1, y = spike_xy(app, "Kick In", 1.0)
    x2, _ = spike_xy(app, "Kick In", 2.0)
    x3, ys = spike_xy(app, "Snare Top", 2.5)
    app.mouse.click(x1, y)
    assert js(app, "() => S.sel") == {"track": "Kick In", "index": 0} and set_state(app)["n"] == 0
    for xx, yy in ((x2, y), (x3, ys)):
        app.keyboard.down("Shift"); app.mouse.click(xx, yy); app.keyboard.up("Shift")
    st = set_state(app)
    assert st["n"] == 3 and sorted(st["tracks"]) == [["Kick In", 2], ["Snare Top", 1]], st
    app.keyboard.down("Shift"); app.mouse.click(x2, y); app.keyboard.up("Shift")                 # off again
    assert set_state(app)["n"] == 2
    app.keyboard.down("Shift"); app.mouse.click(x3, ys); app.keyboard.up("Shift")
    st = set_state(app)
    assert st["n"] == 0 and st["sel"] == {"track": "Kick In", "index": 0}                        # one hit left: the plain selection again
    # Shift-click off a hit is the playhead, as before
    xe, _ = spike_xy(app, "Kick In", 4.0)
    app.keyboard.down("Shift"); app.mouse.click(xe, y); app.keyboard.up("Shift")
    assert abs(js(app, "() => S.playhead") - 4.0) < 0.05
    # a plain click on a hit ends a set; Escape ends it too; Tab (another selected hit) ends it
    drag_box(app, *box_over(app))
    assert set_state(app)["n"] == 5
    app.mouse.click(x1, y)
    assert set_state(app)["n"] == 0
    drag_box(app, *box_over(app))
    app.keyboard.press("Escape"); app.wait_for_function(IDLE)
    assert set_state(app)["n"] == 0 and js(app, "() => S.sel") is None
    drag_box(app, *box_over(app))
    app.evaluate("() => { S.sel = { track: 'Snare Top', index: 2 }; }")                          # what Tab does
    app.wait_for_function("() => hsetCount() === 0")
    # a plain drag on the spike lane still pans, a drag on the wave lane still selects a range (and ends a set)
    drag_box(app, *box_over(app))
    wx, wy = app.evaluate("""() => { const r = document.querySelector('.track[data-name="Kick In"] canvas.wave').getBoundingClientRect(); return [GEO.laneX + 100, r.top + r.height / 2]; }""")
    app.mouse.move(wx, wy); app.mouse.down(); app.mouse.move(wx + 200, wy, steps=5); app.mouse.up()
    st = set_state(app)
    assert st["ln"] is not None and st["n"] == 0
    app.mouse.click(x1, y)
    app.evaluate("() => { lnClearSel(); setView(0, 4); }"); app.wait_for_function(IDLE)
    t0 = js(app, "() => S.view.t0")
    px, py = spike_xy(app, "Kick In", 0.3)
    app.mouse.move(px, py); app.mouse.down(); app.mouse.move(px - 120, py, steps=5); app.mouse.up()
    assert js(app, "() => S.view.t0") > t0 and set_state(app)["n"] == 0                          # a plain drag pans, no box


def test_the_box_is_clipped_to_the_lane_area_and_the_set_is_drawn(project):
    app, sid, _ = project
    a, b = box_over(app)
    app.keyboard.down("Shift"); app.mouse.move(*a); app.mouse.down(); app.mouse.move(*b, steps=5)
    r = app.evaluate("""() => { const e = document.getElementById('hitBox'); if (!e) return null; const r = e.getBoundingClientRect(), L = hbLaneRect();
      return { l: r.left, t: r.top, r: r.right, b: r.bottom, L }; }""")
    assert r is not None and r["l"] >= r["L"]["l"] - 1 and r["b"] <= r["L"]["b"] + 1 and r["r"] - r["l"] > 20 and r["b"] - r["t"] > 20, r
    app.mouse.move(2000, 5000, steps=2)                                                          # far outside the page: the box stays inside the lanes
    r2 = app.evaluate("() => { const r = document.getElementById('hitBox').getBoundingClientRect(), L = hbLaneRect(); return [r.right <= L.r + 1, r.bottom <= L.b + 1]; }")
    assert r2 == [True, True]
    app.mouse.up(); app.keyboard.up("Shift")
    app.wait_for_function(IDLE)
    # the hit lines of the set are drawn yellow on the spike lane (a pixel of the line of a member that is not the primary)
    col = app.evaluate("""() => { const c = document.querySelector('.track[data-name="Snare Top"] canvas.spike'); const x = Math.round(tToX(2.5, laneSize(c)[0])) * (c.width / laneSize(c)[0]);
      const d = c.getContext('2d').getImageData(Math.round(x), 20, 1, 1).data; return [d[0], d[1], d[2]]; }""")
    assert col[0] > 200 and col[1] > 180 and col[2] < 160, col                                    # #ffe066


def test_in_a_daw_page_the_box_works_on_the_rows_of_the_host(host_app, make_project):
    app = host_app
    host_open(app, make_project(tracks=FOUR, seconds=6.0))
    app.set_viewport_size({"width": 900, "height": 400})
    sid = app.evaluate("() => S.sid")
    with_hits(app, sid, {"Kick In": [1.0, 2.0, 5.0], "Snare Top": [1.5, 2.5]})
    app.evaluate("() => setView(0, 6)")
    app.wait_for_function(IDLE)
    a, b = spike_xy(app, "Kick In", 0.8), spike_xy(app, "Snare Top", 3.0)
    drag_box(app, a, b)
    st = set_state(app)
    assert st["n"] == 4 and sorted(st["tracks"]) == [["Kick In", 2], ["Snare Top", 2]], st
    u0 = js(app, "() => S.undo.length")
    app.keyboard.press("Delete")
    edits_done(app)
    wait_until(lambda: js(app, "() => S.undo.length") == u0 + 1, msg="one step")
    assert [len(js(app, "n => S.events[n]", n)) for n in ("Kick In", "Snare Top")] == [1, 0]
    app.keyboard.press("Z"); edits_done(app)
    wait_until(lambda: [len(js(app, "n => S.events[n]", n)) for n in ("Kick In", "Snare Top")] == [3, 2], msg="undo")
