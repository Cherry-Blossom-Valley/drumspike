"""#744: the host page shows its states as icons, with the reason as the tooltip.

Four states of a lane (data-state of its .laneState): not analysed (new), busy, ready with hits, ready with no hits (empty). The Analyze All
button shows idle, busy and done. The first-open chip is an icon (test_short_texts.py). Each state is proved by its icon and its tooltip, and
a fault run (window.__hostStateFault: the state is not updated) shows that these asserts fail when the icon does not follow. The standalone
page has none of the elements."""
import pytest

from app_support import open_project
from test_host_page import FOUR, host_open

TIPS = {"new": "Not analysed yet", "busy": "Analysing", "ready": "1 hit.", "empty": "no hit found"}
GESTURE = "press U to hear it"

PUT = """([events, running, analysed]) => {
  if (!window.__keep) window.__keep = [S.events, analysisRunning, [...HOST_ANALYSED]];
  S.events = events ? Object.fromEntries(S.order.map(n => [n, [{ t: 1, v: 100 }]])) : {};
  analysisRunning = running; HOST_ANALYSED.clear(); if (analysed) S.order.forEach(n => HOST_ANALYSED.add(n));
  hostStateRefresh();
}"""
BACK = """() => { if (!window.__keep) return; [S.events, analysisRunning] = window.__keep; HOST_ANALYSED.clear(); window.__keep[2].forEach(n => HOST_ANALYSED.add(n));
  window.__keep = null; window.__hostStateFault = false; hostStateRefresh(); }"""
LANE = "() => S.order.map(n => { const r = rowOf(n), i = r.querySelector('.laneState'); return [i.dataset.state, i.querySelectorAll('svg').length, r.querySelector('.lane.spike').title, r.querySelector('.lane.wave').title]; })"
BTN = "() => { const b = document.getElementById('analyzeAllBtn'); return [b.dataset.state, b.title]; }"
STATES = {"ready": [True, False, False], "new": [False, False, False], "busy": [False, True, False], "empty": [False, False, True]}


@pytest.fixture
def host(host_app, make_project):
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("() => { window.__keep = null; }")
    yield host_app
    host_app.evaluate(BACK)


def lanes(page, state):
    got = page.evaluate(LANE)
    assert len(got) == 4
    for st, icons, spike, wave in got:
        assert st == state and icons == 1, got
        assert TIPS[state] in spike and spike == wave and GESTURE in spike, got


@pytest.mark.parametrize("state,button", [("ready", "done"), ("new", "idle"), ("busy", "busy"), ("empty", "done")])
def test_each_state_has_its_icon_and_its_tooltip(host, state, button):
    host.evaluate(PUT, STATES["new" if state == "ready" else "ready"])   # the other state first: false before the change
    assert host.evaluate(LANE)[0][0] != state
    host.evaluate(PUT, STATES[state])
    lanes(host, state)
    st, title = host.evaluate(BTN)
    assert st == button, (st, title)
    if button == "busy":
        assert "running" in title
    elif button == "done":
        assert "every track is analysed" in title
    else:
        assert "not every track is analysed" in title


def test_the_icons_differ_in_form(host):
    shapes = {}
    for state, args in STATES.items():
        host.evaluate(PUT, args)
        shapes[state] = host.evaluate("() => rowOf(S.order[0]).querySelector('.laneState').innerHTML")
    assert len(set(shapes.values())) == 4, "not analysed and no hits look different from each other and from busy and ready"


def test_fault_run_the_state_is_not_updated(host):
    """With the fault on, the icon stays as it was: the asserts of the other tests fail on it, so they can fail."""
    host.evaluate(PUT, STATES["ready"])
    host.evaluate("() => { window.__hostStateFault = true; }")
    host.evaluate(PUT, STATES["busy"])
    assert host.evaluate(LANE)[0][0] == "ready" and host.evaluate(BTN)[0] != "busy", "the fault holds the old icons"
    with pytest.raises(AssertionError):
        lanes(host, "busy")
    host.evaluate("() => { window.__hostStateFault = false; hostStateRefresh(); }")
    lanes(host, "busy")


def test_the_standalone_page_has_no_state_icons(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    assert app.evaluate("() => document.querySelectorAll('.laneState').length") == 0
    assert app.evaluate("() => [document.getElementById('analyzeAllBtn').dataset.state, document.querySelector('.lane.spike').title]") == [None, ""]
