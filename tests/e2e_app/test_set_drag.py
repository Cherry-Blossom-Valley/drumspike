"""#716: a plain drag on a hit of the selected set moves the whole set by the same distance, as ONE undo step; a drag held at the
lane edge scrolls the view; a drag of a hit outside the set ends the set and moves that hit alone."""
from app_support import edits_done, invoke, wait_until
from helpers import SR
from test_box_selection import (KICK, SNARE, box_over, doc_normalized, drag_box, project, samples,  # noqa: F401
                                set_state)
from test_follow_strip import IDLE
from test_menus import with_hits  # noqa: F401
from test_modifier_cursors import spike_xy
from test_tempo_map import js


def stored(app, sid):
    return {n: samples(app, sid, n) for n in ("Kick In", "Snare Top")}


def drag_by(app, src_xy, to_xy, hold=None):
    app.mouse.move(*src_xy)
    app.mouse.down()
    app.mouse.move(*to_xy, steps=6)
    if hold:
        hold()
    app.mouse.up()
    app.wait_for_function(IDLE)
    edits_done(app)


def test_a_drag_of_the_set_moves_every_hit_by_the_same_samples_in_one_undo_step(project):
    app, sid, folder = project
    drag_box(app, *box_over(app))
    assert set_state(app)["n"] == 5
    before = stored(app, sid)
    content0 = doc_normalized(folder)
    u0 = js(app, "() => S.undo.length")
    x, y = spike_xy(app, "Kick In", 2.0)
    x2, _ = spike_xy(app, "Kick In", 2.5)
    drag_by(app, (x, y), (x2, y))
    after = stored(app, sid)
    inside = {"Kick In": 3, "Snare Top": 2}
    shifts = {round(a - b) for n, k in inside.items() for a, b in zip(after[n][:k], before[n][:k])}
    assert len(shifts) == 1, (before, after)                                                      # the same sample count for all five
    shift = shifts.pop()
    assert abs(shift - 0.5 * SR) < 0.02 * SR, shift                                               # about the distance of the pointer
    assert after["Kick In"][3:] == before["Kick In"][3:] and after["Snare Top"][2:] == before["Snare Top"][2:]   # the hits outside stay
    wait_until(lambda: js(app, "() => S.undo.length") == u0 + 1, msg="one undo step for the drag")
    top = js(app, "() => S.undo[S.undo.length - 1]")
    assert top["type"] == "group" and top["label"] == "Move 5 Hits" and sorted(len(s["list"]) for s in top["steps"]) == [2, 3]
    assert set_state(app)["n"] == 5                                                               # the set stays: it can be dragged again
    app.keyboard.press("Z")
    edits_done(app)
    wait_until(lambda: stored(app, sid) == before, msg="one undo gives the events back")
    assert invoke(app, "project_clean_check", sid=sid)["dirty"] is False
    invoke(app, "project_save", sid=sid)
    assert doc_normalized(folder) == content0                                                     # byte-identical
    app.keyboard.press("Shift+Z")
    edits_done(app)
    wait_until(lambda: stored(app, sid) == after, msg="one redo moves them again")
    assert js(app, "() => S.undo.length") == u0 + 1


def test_a_drag_held_at_the_right_edge_scrolls_the_view(project):
    app, sid, _ = project
    app.evaluate("() => setView(0, 4)")
    app.wait_for_function(IDLE)
    drag_box(app, *box_over(app))
    assert set_state(app)["n"] == 5
    assert js(app, "() => S.view.t0") == 0                                                        # false before the action
    before = stored(app, sid)
    x, y = spike_xy(app, "Kick In", 2.0)
    right = app.evaluate("() => GEO.laneX + laneWidth() - 4")
    seen = {}

    def hold():
        wait_until(lambda: js(app, "() => S.view.t0") > 0.3, msg="the held drag scrolls the view")
        seen["t0"] = js(app, "() => S.view.t0")

    drag_by(app, (x, y), (right, y), hold)
    assert seen["t0"] > 0.3
    after = stored(app, sid)
    shifts = {round(a - b) for n, k in {"Kick In": 3, "Snare Top": 2}.items() for a, b in zip(after[n][:k], before[n][:k])}
    assert len(shifts) == 1 and shifts.pop() > 2.0 * SR   # the pointer alone went from 2 s to about 4 s of the first view: the scroll added the rest
    assert js(app, "() => S.undo.length") >= 1 and js(app, "() => S.undo[S.undo.length - 1].label") == "Move 5 Hits"


def test_a_drag_of_a_hit_outside_the_set_leaves_the_set_and_moves_that_hit_alone(project):
    app, sid, _ = project
    drag_box(app, *box_over(app))
    assert set_state(app)["n"] == 5
    before = stored(app, sid)
    u0 = js(app, "() => S.undo.length")
    x, y = spike_xy(app, "Kick In", 6.0)                                                          # not in the set
    x2, _ = spike_xy(app, "Kick In", 6.5)
    drag_by(app, (x, y), (x2, y))
    assert set_state(app)["n"] == 0
    after = stored(app, sid)
    assert after["Snare Top"] == before["Snare Top"] and after["Kick In"][:3] == before["Kick In"][:3]
    assert after["Kick In"][3] > before["Kick In"][3]                                             # the one hit moved
    wait_until(lambda: js(app, "() => S.undo.length") == u0 + 1, msg="one step")
    assert js(app, "() => S.undo[S.undo.length - 1].type") == "move"
