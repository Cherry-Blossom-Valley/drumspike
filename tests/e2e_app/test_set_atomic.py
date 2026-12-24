"""#892: a move, a nudge or a delete of a set of hits on several tracks changes all tracks or none. #895: the same for the
velocity drag of the set, and a refused delete keeps the selection.

The page makes one events_edit call per track. The tests plant a refusal of chosen calls in B.eventsEdit (the second track of
the set), as a service that refuses them does."""
import pytest

from app_support import edits_done, invoke, wait_until
from test_box_selection import (KICK, SNARE, box_over, drag_box, project, samples, set_state)  # noqa: F401
from test_follow_strip import IDLE
from test_host_page import FOUR, host_open
from test_menus import with_hits
from test_modifier_cursors import spike_xy
from test_set_drag import drag_by, stored
from test_tempo_map import js
from test_velocity_lane import vel_xy

PLANT = """rules => {
  const real = window.__realEdit || (window.__realEdit = B.eventsEdit), calls = {};
  window.__refusals = [];
  B.eventsEdit = (sid, track, ...rest) => {
    calls[track] = (calls[track] || 0) + 1;
    if (track in rules && calls[track] >= rules[track]) { window.__refusals.push(track); return Promise.reject(new Error("409: planted refusal")); }
    return real(sid, track, ...rest);
  };
}"""


def plant(app, rules=None):
    """Refuse the calls of each track of `rules` ({track: from its n-th call on}). Default: every call of Snare Top, the second
    track of the set."""
    app.evaluate(PLANT, rules or {"Snare Top": 1})


def lift(app):
    app.evaluate("() => { B.eventsEdit = window.__realEdit; }")


def message(app):
    return js(app, "() => document.getElementById('stMsg').textContent")


def page_samples(app, name):
    return sorted(js(app, "n => S.events[n].map(e => Math.round(e.t * S.tracks[n].sr))", name))


def stacks(app):
    return js(app, "() => [S.undo.length, S.redo.length]")


def act(app, sid, what):
    if what == "move":
        x, y = spike_xy(app, "Kick In", 2.0)
        x2, _ = spike_xy(app, "Kick In", 2.5)
        drag_by(app, (x, y), (x2, y))
    else:
        app.keyboard.press("." if what == "nudge" else "Delete")
        edits_done(app)


def select_set(app, sid):
    drag_box(app, *box_over(app))
    st = set_state(app)
    assert st["n"] == 5 and [t for t, _ in st["tracks"]] == ["Kick In", "Snare Top"], st   # Snare Top is the second call


def selection(app):
    st = set_state(app)
    return st["n"], st["tracks"], st["sel"], st["st"]


def check_nothing_changed(app, sid, what, before):
    said = "Nothing was deleted" if what == "delete" else "Nothing moved"
    wait_until(lambda: said in message(app), msg=f"the message {said!r}, not {message(app)!r}")
    edits_done(app)
    assert js(app, "() => window.__refusals") == ["Snare Top"]
    assert stored(app, sid) == before
    assert {n: page_samples(app, n) for n in before} == before   # the page shows the true hits


@pytest.mark.parametrize("what", ["move", "nudge", "delete"])
def test_a_refused_track_leaves_every_track_of_the_set_as_it_was(project, what):
    app, sid, _ = project
    app.evaluate("() => { S.redo = [{ type: 'edit', label: 'Kept' }]; }")
    select_set(app, sid)
    before, undo0 = stored(app, sid), stacks(app)
    plant(app)
    act(app, sid, what)
    check_nothing_changed(app, sid, what, before)
    assert stacks(app) == undo0                                   # no new undo step, the redo step is still there
    wait_until(lambda: invoke(app, "project_clean_check", sid=sid)["dirty"] is False, msg="the project is as saved")


def test_a_full_undo_stack_does_not_hide_the_calls_to_take_back(project):
    app, sid, _ = project
    app.evaluate("() => { S.undo = Array.from({ length: 300 }, () => ({ type: 'edit', label: 'Old' })); }")
    select_set(app, sid)
    before = stored(app, sid)
    plant(app)
    act(app, sid, "nudge")
    check_nothing_changed(app, sid, "nudge", before)
    assert js(app, "() => S.undo.every(s => s.label === 'Old')")


@pytest.mark.parametrize("what", ["move", "nudge", "delete"])
def test_a_refused_way_back_shows_the_true_hits_and_undo_takes_them_back(project, what):
    app, sid, _ = project
    select_set(app, sid)
    before, (u0, _) = stored(app, sid), stacks(app)
    plant(app, {"Snare Top": 1, "Kick In": 2})                    # the first Kick In call runs, the way back is refused
    act(app, sid, what)
    wait_until(lambda: "Only a part changed: Kick In" in message(app), msg=f"the message, not {message(app)!r}")
    edits_done(app)
    after = stored(app, sid)
    assert after["Snare Top"] == before["Snare Top"] and after["Kick In"] != before["Kick In"]
    if what == "delete":                                          # #895: what is still there stays selected
        st = set_state(app)
        assert st["n"] == 2 and st["tracks"] == [["Snare Top", 2]] and st["sel"]["track"] == "Snare Top", st
    assert {n: page_samples(app, n) for n in after} == after      # the true state
    assert stacks(app)[0] == u0 + 1                               # what stayed is one step
    lift(app)
    app.keyboard.press("Z")
    edits_done(app)
    wait_until(lambda: stored(app, sid) == before, msg="Undo takes the part back")


def test_a_refused_undo_of_a_set_nudge_takes_no_track_back(project):
    app, sid, _ = project
    select_set(app, sid)
    before = stored(app, sid)
    plant(app)
    act(app, sid, "nudge")
    check_nothing_changed(app, sid, "nudge", before)
    lift(app)
    act(app, sid, "nudge")
    moved = stored(app, sid)
    assert moved != before
    plant(app, {"Kick In": 1})                                    # the undo runs Snare Top first: it is taken back again
    said = message(app)
    app.keyboard.press("Z")
    edits_done(app)
    wait_until(lambda: message(app) != said and "was refused" in message(app), msg=f"the refusal, not {message(app)!r}")
    assert stored(app, sid) == moved
    lift(app)
    app.keyboard.press("Z")
    edits_done(app)
    wait_until(lambda: stored(app, sid) == before, msg="one undo takes both tracks back")


def delete_is_refused_and_the_set_stays(app, sid, refused):
    select_set(app, sid)
    before, chosen, undo0 = stored(app, sid), selection(app), stacks(app)
    plant(app, {refused: 1})
    app.keyboard.press("Delete")
    wait_until(lambda: f"Nothing was deleted: {refused}" in message(app), msg=f"the message, not {message(app)!r}")
    edits_done(app)
    app.wait_for_function(IDLE)
    assert stored(app, sid) == before and stacks(app) == undo0
    assert selection(app) == chosen                               # the set and its first hit, as before
    lift(app)
    app.keyboard.press("Delete")                                  # no new selection is needed
    edits_done(app)
    wait_until(lambda: sum(map(len, stored(app, sid).values())) == sum(map(len, before.values())) - 5, msg="the set is deleted")


@pytest.mark.parametrize("refused", ["Kick In", "Snare Top"])
def test_a_refused_delete_keeps_the_selection(project, refused):
    app, sid, _ = project
    delete_is_refused_and_the_set_stays(app, sid, refused)


def velocities(app, sid):
    return {n: [e["v"] for e in invoke(app, "events_get", sid=sid, name=n)["events"]] for n in ("Kick In", "Snare Top")}


def page_velocities(app):
    return js(app, "() => Object.fromEntries(['Kick In', 'Snare Top'].map(n => [n, S.events[n].map(e => e.v)]))")


def lanes(app):
    """The pictures of the velocity lanes of the two tracks, with the pointer off them (no hover label)."""
    app.mouse.move(2, 2)
    app.wait_for_function(IDLE)
    return js(app, "() => ['Kick In', 'Snare Top'].map(n => document.querySelector(`.track[data-name=\\\"${n}\\\"] canvas.vel`).toDataURL())")


def velocity_drag(app):
    x, y = vel_xy(app, "Kick In", 2.0, 0.5)
    app.mouse.move(x, y)
    app.mouse.down()
    app.mouse.move(x, y - 30, steps=4)
    app.mouse.up()
    edits_done(app)


def with_lanes(app, sid):
    app.evaluate("() => { if (!VL.on) vlToggle(); }")
    app.wait_for_function(IDLE)
    select_set(app, sid)


def velocity_drag_is_all_or_nothing(app, sid):
    with_lanes(app, sid)
    before, chosen, undo0, drawn = velocities(app, sid), selection(app), stacks(app), lanes(app)
    plant(app)
    velocity_drag(app)
    wait_until(lambda: "No velocity changed: Snare Top" in message(app), msg=f"the message, not {message(app)!r}")
    assert js(app, "() => window.__refusals") == ["Snare Top"]
    assert velocities(app, sid) == before and stacks(app) == undo0
    wait_until(lambda: page_velocities(app) == before, msg="the page shows the old velocities")
    wait_until(lambda: lanes(app) == drawn, msg="the lanes and their handles are drawn as before")
    assert selection(app) == chosen
    lift(app)
    velocity_drag(app)                                            # a good drag: both tracks, one undo step
    wait_until(lambda: stacks(app)[0] == undo0[0] + 1, msg="one step")
    after = velocities(app, sid)
    assert all(after[n] != before[n] for n in before) and page_velocities(app) == after
    app.keyboard.press("Z")
    edits_done(app)
    wait_until(lambda: velocities(app, sid) == before, msg="one undo takes both tracks back")


def test_a_velocity_drag_of_the_set_changes_every_track_or_none(project):
    app, sid, _ = project
    velocity_drag_is_all_or_nothing(app, sid)


def test_a_refused_way_back_of_a_velocity_drag_is_one_undo_step(project):
    app, sid, _ = project
    with_lanes(app, sid)
    before, (u0, _) = velocities(app, sid), stacks(app)
    plant(app, {"Snare Top": 1, "Kick In": 2})
    velocity_drag(app)
    wait_until(lambda: "Only a part changed: Kick In" in message(app), msg=f"the message, not {message(app)!r}")
    edits_done(app)
    after = velocities(app, sid)
    assert after["Snare Top"] == before["Snare Top"] and after["Kick In"] != before["Kick In"]
    wait_until(lambda: page_velocities(app) == after, msg="the true state")
    assert stacks(app)[0] == u0 + 1
    lift(app)
    app.keyboard.press("Z")
    edits_done(app)
    wait_until(lambda: velocities(app, sid) == before, msg="Undo takes the part back")


def daw_set(app, make_project):
    host_open(app, make_project(tracks=FOUR, seconds=8.0))
    sid = app.evaluate("() => S.sid")
    with_hits(app, sid, {"Kick In": KICK, "Snare Top": SNARE})
    app.evaluate("() => { S.playhead = 0.1; setView(0, 8); }")
    app.wait_for_function(IDLE)
    return sid


def test_in_a_daw_page_a_velocity_drag_changes_every_track_or_none(host_app, make_project):
    velocity_drag_is_all_or_nothing(host_app, daw_set(host_app, make_project))


@pytest.mark.parametrize("refused", ["Kick In", "Snare Top"])
def test_in_a_daw_page_a_refused_delete_keeps_the_selection(host_app, make_project, refused):
    delete_is_refused_and_the_set_stays(host_app, daw_set(host_app, make_project), refused)


@pytest.mark.parametrize("what", ["move", "nudge", "delete"])
def test_in_a_daw_page_a_refused_track_changes_nothing(host_app, make_project, what):
    app = host_app
    sid = daw_set(app, make_project)
    select_set(app, sid)
    before, undo0 = {n: samples(app, sid, n) for n in ("Kick In", "Snare Top")}, stacks(app)
    plant(app)
    act(app, sid, what)
    check_nothing_changed(app, sid, what, before)
    assert stacks(app) == undo0


def waiting_write_fires_during_the_drag(app, sid):
    """#899: a delayed write of the second track waits when the drag starts and fires before the release."""
    with_lanes(app, sid)
    before = velocities(app, sid)
    x, y = vel_xy(app, "Kick In", 2.0, 0.5)
    # the write waits (its timer is held, so the test fires it at a known moment)
    app.evaluate("() => { markDirty('Snare Top'); clearTimeout(saveTimers['Snare Top'].timer); }")
    app.mouse.move(x, y)
    app.mouse.down()
    app.mouse.move(x, y - 30, steps=4)
    app.evaluate("async () => { if (hasPendingWrite('Snare Top')) await pushEvents('Snare Top'); }")
    wait_until(lambda: not js(app, "() => hasPendingWrite('Snare Top')"), msg="the write is out")
    assert velocities(app, sid) == before                         # the service holds no preview value
    app.mouse.up()
    edits_done(app)
    wait_until(lambda: velocities(app, sid)["Snare Top"] != before["Snare Top"], msg="the drag is stored")
    app.keyboard.press("Z")
    edits_done(app)
    wait_until(lambda: velocities(app, sid) == before, msg="Undo gives the true old velocities")


def test_a_waiting_write_of_another_track_holds_no_preview_value_of_a_velocity_drag(project):
    app, sid, _ = project
    waiting_write_fires_during_the_drag(app, sid)


def test_in_a_daw_page_a_waiting_write_of_another_track_holds_no_preview_value(host_app, make_project):
    waiting_write_fires_during_the_drag(host_app, daw_set(host_app, make_project))
