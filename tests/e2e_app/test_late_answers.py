"""#921: an answer that arrives for another project, or for a load that another one replaced, is dropped: no hits, no undo
step, no dirty mark, no page error. Every test holds one answer of the service, does the action, then releases the answer. The
wait for the end of the held action is false before the release."""
import pytest

from app_support import open_project, wait_until

TRACKS = ["Kick In", "Snare Top"]


def analyse(page):
    page.evaluate("() => runAnalysis(S.order, false)")
    wait_until(lambda: page.evaluate("() => !analysisRunning && S.order.every(n => (S.events[n] || []).length > 0)"),
               timeout=60, msg="the tracks are analysed")
    page.evaluate("() => saveProjectNow()")


def hold(page, command):
    """Holds the next answer of `command`: the service has done the call, the page does not know it yet."""
    held = []

    def one(route):
        if held:
            route.continue_()
        else:
            held.append((route, route.fetch()))

    page.route(f"**/invoke/{command}", one)
    return held


def release(held):
    route, answer = held[0]
    route.fulfill(response=answer)


def close_open_project(page):
    """Project > Close of the open project; the page then shows another open project of the bridge, or none."""
    sid = page.evaluate("() => S.sid")
    page.evaluate("() => { closeProject(S.sid, 'x'); }")
    discard = page.get_by_role("button", name="Discard changes")
    wait_until(lambda: discard.is_visible() or page.evaluate("s => S.sid !== s", sid), msg="the close asks or is done")
    if discard.is_visible():
        discard.click()
    wait_until(lambda: page.evaluate("s => S.sid !== s", sid), msg="the service closed the project")
    return sid


def state(page):
    return page.evaluate("""() => ({ name: S.name, events: JSON.stringify(S.events), tracks: JSON.stringify(S.tracks),
        undo: S.undo.length, redo: S.redo.length, dirty: S.dirty })""")


# the action sets window.__ended when its promise has ended: false while the answer is held
RUN = "([code]) => { window.__ended = 0; Promise.resolve((0, eval)(code)).finally(() => { window.__ended = 1; }); }"


def switch_under_a_held_answer(page, make_project, command, code, before=None):
    """A is analysed, `code` asks for `command`; B opens while the answer is held. B stays as it was opened."""
    a, b = make_project(), make_project(seconds=6.0)
    open_project(page, a)
    analyse(page)
    if before:
        page.evaluate(before)
    held = hold(page, command)
    page.evaluate(RUN, [code])
    wait_until(lambda: held, msg=f"{command} is on its way")
    open_project(page, b)
    want = state(page)
    assert page.evaluate("() => window.__ended") == 0
    release(held)
    wait_until(lambda: page.evaluate("() => window.__ended") == 1, msg="the action of the first project ends")
    page.wait_for_timeout(500)   # a follow-up call or a rejection comes after the end of the action
    assert state(page) == want
    assert page.errors == []


def test_a_project_switch_during_reanalyze_selection(app, make_project):
    switch_under_a_held_answer(app, make_project, "reanalyze_selection",
                               "runReanalyzeSelection({ track: 'Kick In', t0: 0.2, t1: 2.0 }, false)")


def test_a_project_switch_during_a_follow_change(app, make_project):
    switch_under_a_held_answer(app, make_project, "track_set_follow", "setTrackFollow('Snare Top', 'Kick In')")


def test_a_project_switch_during_the_read_of_a_range_delete(app, make_project):
    # the answer is only a read, but the delete that follows it acts on the track of the same name in the open project
    a, b = make_project(), make_project(seconds=6.0)
    open_project(app, b)
    analyse(app)
    open_project(app, a)
    analyse(app)
    held = hold(app, "events_get")
    app.evaluate(RUN, ["LN.sel = { track: 'Kick In', t0: 0.2, t1: 2.0 }; rangeDelete()"])
    wait_until(lambda: held, msg="the read of the hits is on its way")
    open_project(app, b)
    want = state(app)
    assert app.evaluate("() => S.events['Kick In'].length") > 0
    assert app.evaluate("() => window.__ended") == 0
    release(held)
    wait_until(lambda: app.evaluate("() => window.__ended") == 1, msg="the delete ends")
    app.wait_for_timeout(500)
    assert state(app) == want
    assert app.errors == []


def test_a_project_close_during_a_stored_re_pick(app, make_project):
    # an open waits for a stored re-pick, a close does not: the page then shows another open project with the same track names
    a, b = make_project(), make_project(seconds=6.0)
    open_project(app, b)
    analyse(app)
    open_project(app, a)
    analyse(app)
    app.evaluate("() => setInspector(true)")
    app.evaluate("n => setSelTrack(n)", "Kick In")
    wait_until(lambda: app.evaluate("() => HG.name === 'Kick In' && !!HG.d"), msg="the histograms of the track")
    held = hold(app, "track_repick")
    app.evaluate("""() => { const f = document.querySelector('#insParams .pSens'); f.value = 60;
        f.dispatchEvent(new Event('change')); }""")
    wait_until(lambda: held, msg="the re-pick is on its way")
    close_open_project(app)
    wait_until(lambda: app.evaluate("() => S.loaded === loadGen() && !!S.events['Kick In']"), msg="the next project is loaded")
    want = state(app)
    assert app.evaluate("() => HG.storing") == 1
    release(held)
    wait_until(lambda: app.evaluate("() => HG.storing") == 0, msg="the re-pick ends")
    app.wait_for_timeout(500)
    assert state(app) == want
    assert app.errors == []


# the load after an analysis: the first events_get is held, and window.__applied counts its end
LOAD = """() => { window.__applied = 0; const f = loadEventsOnly;
  loadEventsOnly = () => f().finally(() => { window.__applied++; }); runAnalysis(S.order, false); }"""


def held_load(page):
    events = []

    def first(route):
        events.append(route)
        if len(events) > 1:
            route.continue_()

    page.route("**/invoke/events_get", first)
    page.evaluate(LOAD)
    wait_until(lambda: events, timeout=60, msg="the load asks for the hits of the first track")
    return events


def test_a_project_close_during_the_load_after_an_analysis(app, make_project):
    open_project(app, make_project())
    events, lists = held_load(app), []
    freed = []

    def hold_list(route):   # the page has S.sid = null and waits before it loads what comes next
        if freed:
            route.continue_()
        else:
            lists.append(route)

    app.route("**/invoke/project_list", hold_list)
    closed = close_open_project(app)
    wait_until(lambda: lists, msg="the page asks for the list")
    assert app.evaluate("() => window.__applied") == 0
    events[0].continue_()   # the service answers 404: no such project
    wait_until(lambda: app.evaluate("() => window.__applied") == 1, msg="the load after the analysis ends")
    freed.append(True)
    for r in lists:
        r.continue_()
    wait_until(lambda: app.evaluate("s => S.sid !== s && S.loaded === loadGen()", closed), msg="the next view is loaded")
    app.wait_for_timeout(300)
    assert app.errors == []


@pytest.mark.parametrize("victim", TRACKS, ids=["the asked track", "a later track"])
def test_a_track_removal_during_the_load_after_an_analysis(app, make_project, victim):
    open_project(app, make_project())
    events = held_load(app)
    removes = hold(app, "tracks_remove")   # the service removed the track, the page does not know it yet
    app.evaluate("n => { removeTrack(n); }", victim)
    app.get_by_role("button", name="Remove", exact=True).click()
    wait_until(lambda: removes, msg="the service removed the track")
    assert app.evaluate("() => window.__applied") == 0
    events[0].continue_()
    app.wait_for_timeout(500)   # the load goes on while the page waits for the answer of the removal
    release(removes)
    rest = [n for n in TRACKS if n != victim]
    wait_until(lambda: app.evaluate("o => S.order.join() === o && S.loaded === loadGen()", ",".join(rest)),
               msg="the project without the track is loaded")
    wait_until(lambda: app.evaluate("() => window.__applied") == 1, msg="the load after the analysis ends")
    app.wait_for_timeout(300)
    assert app.errors == []
    assert app.evaluate("() => Object.keys(S.events)") == rest
    assert app.evaluate("() => S.undo.length") == 1   # the removal and no other step
