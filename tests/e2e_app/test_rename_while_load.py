"""#893: after an analysis the page loads the hits track by track. A track that the user renames during that load must
not be asked for by its old name: the load of the renamed project takes over. The test holds an answer of the load (and,
in the second case of each track, the answer of the rename: the service renamed, the page does not know it yet)."""
import pytest

from app_support import open_project, wait_until


@pytest.mark.parametrize("rename_held", [False, True], ids=["rename answered", "rename on its way"])
@pytest.mark.parametrize("renamed", ["Kick In", "Snare Top"], ids=["the asked track", "a later track"])
def test_a_rename_while_the_hits_load_after_an_analysis(app, make_project, renamed, rename_held):
    open_project(app, make_project())
    events, renames = [], []

    def hold_first_events(route):
        events.append(route)
        if len(events) > 1:
            route.continue_()

    def hold_rename(route):
        renames.append((route, route.fetch()))

    app.route("**/invoke/events_get", hold_first_events)
    if rename_held:
        app.route("**/invoke/track_rename", hold_rename)
    app.evaluate("""() => { window.__applied = 0; const f = loadEventsOnly;
      loadEventsOnly = () => f().finally(() => { window.__applied++; }); runAnalysis(S.order, false); }""")
    wait_until(lambda: events, timeout=60, msg="the load asks for the hits of the first track")
    assert app.evaluate("() => window.__applied") == 0

    app.evaluate("n => setSelTrack(n)", renamed)
    app.locator("#insName").fill("Other")
    app.locator("#insName").blur()
    new_order = ["Other" if n == renamed else n for n in ["Kick In", "Snare Top"]]
    if rename_held:
        wait_until(lambda: renames, msg="the service renamed the track")
        events[0].continue_()
        app.wait_for_timeout(500)   # the load goes on while the page waits for the answer of the rename
        route, answer = renames[0]
        route.fulfill(response=answer)
    wait_until(lambda: app.evaluate("o => S.order.join() === o && S.loaded === loadGen()", ",".join(new_order)),
               msg="the renamed project is loaded")
    if not rename_held:
        events[0].continue_()
    wait_until(lambda: app.evaluate("() => window.__applied") == 1, msg="the load after the analysis ends")

    app.wait_for_timeout(300)   # a rejection of the load reaches the window after the load ended
    assert app.errors == []
    assert app.evaluate("() => Object.keys(S.events).sort()") == sorted(new_order)
    assert app.evaluate("() => S.order.every(n => S.events[n].length > 0)")
