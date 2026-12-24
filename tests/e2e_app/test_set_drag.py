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


def set_shifts(before, after):
    """The sample shifts of the hits of the box (Kick In 3, Snare Top 2). The hit of each track outside the box is taken out by
    its position, not by the order of the list: a set that moves far passes it (#889)."""
    out = set()
    for n, k in {"Kick In": 3, "Snare Top": 2}.items():
        rest = before[n][k:]
        assert set(rest) <= set(after[n]) and len(after[n]) == len(before[n]), (before, after)   # the hits outside stay
        out |= {b - a for a, b in zip(before[n][:k], [v for v in after[n] if v not in rest])}
    return out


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
    shifts = set_shifts(before, after)
    assert len(shifts) == 1, (before, after)                                                      # the same sample count for all five
    shift = shifts.pop()
    assert abs(shift - 0.5 * SR) < 0.02 * SR, shift                                               # about the distance of the pointer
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
    shifts = set_shifts(before, after)
    assert len(shifts) == 1 and shifts.pop() > 2.0 * SR, (before, after)   # the pointer alone went from 2 s to about 4 s of the first view: the scroll added the rest
    assert js(app, "() => S.undo.length") >= 1 and js(app, "() => S.undo[S.undo.length - 1].label") == "Move 5 Hits"


def test_the_set_stops_together_at_the_end_of_the_audio(project):
    """#889: the last hit of the set reaches the end of the audio and the whole set stops there. Before, the service refused the
    call of the track that went past the end and stored the other one: the set came apart."""
    app, sid, _ = project
    app.evaluate("() => setView(0, 4)")
    app.wait_for_function(IDLE)
    drag_box(app, *box_over(app))
    assert set_state(app)["n"] == 5
    before = stored(app, sid)
    x, y = spike_xy(app, "Kick In", 2.0)
    right = app.evaluate("() => GEO.laneX + laneWidth() - 4")

    def hold():
        wait_until(lambda: js(app, "() => S.view.t0") >= 4.0 - 1e-9, msg="the held drag scrolls to the end")
        app.mouse.move(spike_xy(app, "Kick In", 7.25)[0], y)   # 5.25 s from the start: the Kick In hit of 3 s would pass 8 s, the Snare Top hits not

    drag_by(app, (x, y), (right, y), hold)

    def shifts():
        return set_shifts(before, stored(app, sid))

    end = 8 * SR - 1 - round(3.0 * SR)   # the room of the last hit of the set
    assert shifts() == {end}, (shifts(), end)
    assert js(app, "() => S.undo[S.undo.length - 1].label") == "Move 5 Hits"
    u1 = js(app, "() => S.undo.length")
    app.keyboard.press(".")   # nudge later: the set is at the end, no hit of it moves
    edits_done(app)
    assert shifts() == {end}, shifts()
    assert js(app, "() => S.undo.length") == u1
    app.keyboard.press(",")   # nudge earlier: every hit of the set by the same sample
    edits_done(app)
    wait_until(lambda: shifts() == {end - 1}, msg="the nudge moves the whole set")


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
