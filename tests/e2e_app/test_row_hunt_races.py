"""The row hunt: a second action while the writes of the first one are on their way, on a DAW row with 2 and 3 audio files.

A planted gate holds one service call of the first action (a re-pick of a long file takes that long). After both actions and an
empty queue every file must hold both changes, and the page must show the stored state."""
import pytest

from app_support import inspect_track, open_project
from row_hunt_support import (NAMES, build, close_row, diff, open_row, own_settings, page_differs, rows, settle, snapshot)
from test_row_hunt import field
from test_row_hunt_faults import SLOW, done
from test_subtracks import analyse

FOUND = "found by the row hunt: "

# the n-th call of B[fn] that `when` selects waits until window.__go() is called
GATE = """([fn, track, store]) => {
  const real = B[fn];
  window.__held = 0;
  let open = null;
  const gate = new Promise(r => { open = r; });
  window.__go = () => { B[fn] = real; open(); };
  B[fn] = async (...a) => {
    if (!window.__held && a[1] === track && (!store || a[3])) { window.__held = 1; await gate; }
    return real(...a);
  };
}"""


def gate(page, fn, track, store=False):
    page.evaluate(GATE, [fn, track, store])


def held(page):
    page.wait_for_function("() => window.__held === 1")


def release(page):
    page.wait_for_timeout(600)
    page.evaluate("() => window.__go()")
    page.wait_for_timeout(600)
    settle(page)


@pytest.fixture(params=[2, 3], ids=["2files", "3files"])
def row(host_app, make_project, tmp_path, request):
    names = open_row(host_app, make_project, tmp_path, request.param)
    own_settings(host_app, names)
    yield host_app, names
    close_row(host_app)


# a second Inspector change while the writes of a row re-pick are slow: the service takes one writer (see test_row_hunt_faults.SLOW)
SECOND = {
    "refine": (".pRefineLo", "-5", "refine_lo_ms", -5),
    "floor": (".pVLo", "-20", "vel_lo_db", -20),
    "ceiling": (".pVHi", "-1", "vel_hi_db", -1),
}


@pytest.mark.parametrize("ms", [150, 700])
@pytest.mark.parametrize("what", list(SECOND))
def test_a_change_during_a_slow_row_re_pick_is_on_every_file_or_on_none(row, what, ms):
    page, names = row
    cls, value, k, want = SECOND[what]
    before = snapshot(page, names)
    page.evaluate(SLOW.replace("700", str(ms)))
    field(page, names, ".pSens", "60")
    page.wait_for_timeout(300)
    field(page, names, cls, value)
    page.wait_for_timeout(ms * 8 + 1500)
    done(page)
    now = snapshot(page, names)
    assert {n: now[n]["params"].get("sensitivity") for n in names} == {n: 60 for n in names}
    got = [now[n]["params"].get(k) == want for n in names]
    assert all(got) or [now[n]["params"].get(k) for n in names] == [before[n]["params"].get(k) for n in names], now
    assert page_differs(page, names, now) == []


def second_release(page, names, wait_first):
    """Release the slider at 60, then at 90 (while the first store is on its way, or after it)."""
    n0 = page.evaluate("() => S.undo.length")
    if wait_first:
        field(page, names, ".pSens", "60")
        settle(page)
        field(page, names, ".pSens", "90")
        settle(page)
    else:
        gate(page, "repick", names[0], store=True)
        field(page, names, ".pSens", "60")
        held(page)
        field(page, names, ".pSens", "90")
        release(page)
    return n0


@pytest.mark.parametrize("wait_first", [True, False], ids=["one-after-the-other", "overlap"])
def test_a_second_sensitivity_release_reaches_every_file_of_the_row(row, wait_first):
    page, names = row
    n0 = second_release(page, names, wait_first)
    now = snapshot(page, names)
    assert {n: now[n]["params"].get("sensitivity") for n in names} == {n: 90 for n in names}
    assert page_differs(page, names, now) == []
    assert page.evaluate("() => S.undo.length") == n0 + 2


@pytest.mark.parametrize("wait_first", [True, False], ids=["one-after-the-other", "overlap"])
def test_standalone_a_second_sensitivity_release_shows_the_stored_hits(app, make_project, tmp_path, wait_first):
    names = [NAMES[0]]
    open_project(app, build(make_project, tmp_path, names))
    analyse(app)
    inspect_track(app, names[0])
    n0 = second_release(app, names, wait_first)
    now = snapshot(app, names)
    assert now[names[0]]["params"].get("sensitivity") == 90
    assert page_differs(app, names, now) == []
    assert app.evaluate("() => S.undo.length") == n0 + 2


def undo_one(page):
    page.evaluate("() => { undo(); }")
    settle(page)


def test_two_overlapping_sensitivity_releases_undo_one_step_each(row):
    page, names = row
    start = snapshot(page, names)
    second_release(page, names, False)
    for want in (60, start[names[0]]["params"].get("sensitivity")):
        undo_one(page)
        now = snapshot(page, names)
        assert now[names[0]]["params"].get("sensitivity") == want
        assert page_differs(page, names, now) == []
    assert [n for n, w in diff(start, snapshot(page, names)).items() if {x for x in w if x.startswith("hits")}] == []


def test_a_second_release_is_kept_when_the_inspector_is_built_again(row):
    page, names = row
    gate(page, "repick", names[0], store=True)
    field(page, names, ".pSens", "60")
    held(page)
    field(page, names, ".pSens", "90")
    page.evaluate("() => syncInspector(true)")
    release(page)
    now = snapshot(page, names)
    assert {n: now[n]["params"].get("sensitivity") for n in names} == {n: 90 for n in names}
    assert page_differs(page, names, now) == []


def test_two_loudness_fields_in_a_row_undo_one_step_at_a_time(row):
    page, names = row
    start = snapshot(page, names)
    field(page, names, ".pVLo", "-20")
    settle(page)
    field(page, names, ".pVHi", "-1")
    settle(page)
    now = snapshot(page, names)
    assert {n: (now[n]["params"]["vel_lo_db"], now[n]["params"]["vel_hi_db"]) for n in names} == {n: (-20, -1) for n in names}
    assert page_differs(page, names, now) == []
    for _ in range(2):
        page.evaluate("() => { undo(); }")
        settle(page)
    back = snapshot(page, names)
    assert {n: w for n, w in diff(start, back).items() if w} == {}, "two Undos give the start"
    assert page_differs(page, names, back) == []


ACTS = {
    "shift": (".pShift", "100", "shiftSet"),
    "refine": (".pRefineLo", "-5", "paramsSet"),
    "floor": (".pVLo", "-20", "velocitySet"),
    "sensitivity": (".pSens", "60", "repick"),
}


@pytest.mark.parametrize("what", list(ACTS))
def test_a_daw_row_change_while_the_writes_wait_loses_nothing(row, what):
    """The DAW takes the second clip off the track while the row action is between the files: every stored file still gets the change."""
    page, names = row
    cls, value, fn = ACTS[what]
    before = snapshot(page, names)
    gate(page, fn, names[1], store=what == "sensitivity")
    field(page, names, cls, value)
    held(page)
    keep = [n for n in names if n != names[1]]
    p = rows(keep, gen=2)
    p["gone"] = []
    page.evaluate("p => HT.take(p)", p)
    release(page)
    now = snapshot(page, names)
    for n, words in diff(before, now).items():
        assert words, f"{n} did not get the change"
    assert page_differs(page, names, now) == []


@pytest.mark.parametrize("what", ["sensitivity", "floor"])
def test_analyze_all_while_a_row_change_runs_keeps_the_change_on_every_file(row, what):
    page, names = row
    cls, value, fn = ACTS[what]
    k = {"sensitivity": "sensitivity", "floor": "vel_lo_db"}[what]
    gate(page, fn, names[1], store=what == "sensitivity")
    field(page, names, cls, value)
    held(page)
    page.evaluate("() => { runAnalysis(S.order, true); }")
    release(page)   # #903: the analysis waits for the writes of the row change (flushEvents)
    page.wait_for_function("() => !analysisRunning", timeout=90000)
    settle(page)
    now = snapshot(page, names)
    assert {n: now[n]["params"].get(k) for n in names} == {n: int(value) for n in names}
    assert page_differs(page, names, now) == []
