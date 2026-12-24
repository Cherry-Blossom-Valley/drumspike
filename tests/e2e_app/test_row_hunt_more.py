"""The row hunt, the cells outside the common table: the Advanced settings, the Re-analyze button, the export while a row re-pick
runs, and the proof that each check of the table can fire."""
import pytest

from app_support import inspect_track, invoke, open_project
from row_hunt_support import (NAMES, build, close_row, diff, export_differs, open_row, own_settings, page_differs, settle, snapshot)
from test_host_learn_row import sens150
from test_subtracks import analyse
from test_row_hunt import field, key
from test_row_hunt_races import gate, held

FOUND = "found by the row hunt: "


@pytest.fixture(params=[2, 3], ids=["2files", "3files"])
def row(host_app, make_project, tmp_path, request):
    names = open_row(host_app, make_project, tmp_path, request.param)
    own_settings(host_app, names)
    yield host_app, names
    close_row(host_app)


def analyse_all(page):
    page.evaluate("() => { runAnalysis(S.order, true); }")
    page.wait_for_function("() => !analysisRunning", timeout=90000)
    settle(page)


# the Advanced settings that take effect at the next analysis: id -> (field, value, stored key)
ADVANCED = {"min-gap": (".pGap", "50", "min_gap_ms", 50), "snap-off": (".pRefine", False, "refine", False)}


@pytest.mark.xfail(strict=True, reason=FOUND + "Minimum gap and Snap to attack reach only the first file of a DAW row")
@pytest.mark.parametrize("what", list(ADVANCED))
def test_an_advanced_setting_reaches_every_file_of_the_row(row, what):
    page, names = row
    cls, value, k, want = ADVANCED[what]
    field(page, names, cls, value)
    settle(page)
    analyse_all(page)
    now = snapshot(page, names)
    assert {n: now[n]["params"].get(k) for n in names} == {n: want for n in names}


@pytest.mark.parametrize("what", list(ADVANCED))
def test_the_advanced_setting_reaches_the_first_file(row, what):
    """The plant check of the test above: the same steps store the value of the first file."""
    page, names = row
    cls, value, k, want = ADVANCED[what]
    field(page, names, cls, value)
    settle(page)
    analyse_all(page)
    assert snapshot(page, names)[names[0]]["params"].get(k) == want


def count_analyses(page):
    page.evaluate("""() => { window.__analysed = []; const real = B.analyze;
      B.analyze = (...a) => { window.__analysed.push(JSON.stringify(a)); return real(...a); }; }""")


@pytest.mark.xfail(strict=True, reason=FOUND + "the Re-analyze button of a DAW row analyses only the first file")
def test_the_re_analyze_button_analyses_every_file_of_the_row(row):
    page, names = row
    inspect_track(page, names[0])
    count_analyses(page)
    page.locator("#insParams .bReanalyze").click()
    page.wait_for_function("() => window.__analysed.length || !document.querySelector('#reanalyzeModal').classList.contains('hidden')")
    if page.locator("#raKeep").is_visible():
        page.locator("#raKeep").click()
    page.wait_for_function("() => window.__analysed.length && !analysisRunning", timeout=90000)
    seen = " ".join(page.evaluate("window.__analysed"))
    assert names[0] in seen, seen
    assert [n for n in names if n not in seen] == [], seen


def stored_sensitivity(page, names):
    now = snapshot(page, names)
    return [now[n]["params"].get("sensitivity") for n in names]


def test_the_wait_before_an_export_covers_a_running_row_re_pick(row):
    """openExport and the export run call flushEvents before they hand the hits out (static/export.js)."""
    page, names = row
    gate(page, "repick", names[1], store=True)
    field(page, names, ".pSens", "60")
    held(page)
    page.evaluate("() => { window.__flushed = false; flushEvents().then(() => { window.__flushed = true; }); }")
    page.wait_for_timeout(1500)
    early, seen = page.evaluate("window.__flushed"), stored_sensitivity(page, names)
    page.evaluate("() => window.__go()")
    settle(page)
    assert stored_sensitivity(page, names) == [60] * len(names), "after the queue: every file"
    assert not early, f"flushEvents answered while the files held {seen}"


def test_standalone_the_wait_before_an_export_covers_a_running_re_pick(app, make_project, tmp_path):
    names = [NAMES[0]]
    open_project(app, build(make_project, tmp_path, names))
    analyse(app)
    inspect_track(app, names[0])
    gate(app, "repick", names[0], store=True)
    field(app, names, ".pSens", "60")
    held(app)
    app.evaluate("() => { window.__flushed = false; flushEvents().then(() => { window.__flushed = true; }); }")
    app.wait_for_timeout(1500)
    assert not app.evaluate("window.__flushed"), "flushEvents answered before the store"
    app.evaluate("() => window.__go()")
    app.wait_for_function("() => window.__flushed", timeout=20000)
    assert stored_sensitivity(app, names) == [60]


@pytest.fixture(params=[2, 3], ids=["2files", "3files"])
def plain_row(host_app, make_project, tmp_path, request):
    names = open_row(host_app, make_project, tmp_path, request.param)
    yield host_app, names
    close_row(host_app)


def learned(page, names):
    """Forget This on a hit of the first file (a row-wide mark), then the Inspector of the row."""
    key(page, names[0], 1, "Shift+K")
    page.wait_for_timeout(800)
    settle(page)
    inspect_track(page, names[0])
    now = snapshot(page, names)
    for n in names:
        assert any(e.get("filtered") for e in now[n]["events"]), f"{n}: the mark takes hits out of every file"


@pytest.mark.xfail(strict=True, reason=FOUND + "Learn Filter off on a DAW row leaves the other files filtered")
def test_learn_filter_off_on_a_row_brings_back_the_hits_of_every_file(plain_row):
    page, names = plain_row
    learned(page, names)
    page.locator("#insParams .lnFilterBox").click()
    page.wait_for_timeout(800)
    settle(page)
    assert not page.locator("#insParams .lnFilterBox").is_checked(), "the box of the row shows off"
    now = snapshot(page, names)
    assert {n: sum(bool(e.get("filtered")) for e in now[n]["events"]) for n in names} == {n: 0 for n in names}


def test_learn_filter_off_brings_back_the_hits_of_the_first_file(plain_row):
    """The plant check of the test above."""
    page, names = plain_row
    learned(page, names)
    page.locator("#insParams .lnFilterBox").click()
    page.wait_for_timeout(800)
    settle(page)
    assert not any(e.get("filtered") for e in snapshot(page, names)[names[0]]["events"])


@pytest.mark.xfail(strict=True, reason=FOUND + "a preset compares the first file of a DAW row only, the other files keep their values")
def test_a_preset_reaches_the_files_that_differ_when_the_first_one_matches(row):
    page, names = row
    page.evaluate("""async n => { S.tracks[n].params.min_gap_ms = 50; await B.paramsSet(S.sid, n, S.tracks[n].params);
      S.tracks[n].note = 40; await B.setNote(S.sid, n, 40); }""", names[0])
    page.evaluate("""() => { window.__preset = hdLoadPreset({ name: 'Hunt', roles: { kick: { notes: [40], params: { min_gap_ms: 50 } } } }); }""")
    page.wait_for_timeout(500)
    load = page.locator("#confirmActions button[data-act='load']")
    if load.is_visible():
        load.click()
    page.evaluate("() => window.__preset")
    settle(page)
    now = snapshot(page, names)
    assert {n: (now[n]["params"].get("min_gap_ms"), now[n]["note"]) for n in names} == {n: (50, 40) for n in names}


REFINE = {"refine-after": (".pRefineHi", "9"), "refine-before": (".pRefineLo", "-5")}
MARK = ["K", "Shift+K"]


def times(page, names):
    now = snapshot(page, names)
    return {n: [round(e["t"], 3) for e in now[n]["events"]] for n in names}


def learn_this_after(page, names, what, mark="K"):
    """A changed refine window (it applies at the next analysis), then Learn This (K) or Forget This (Shift+K) on the first hit.
    The guide (chapter 11): "Learn This never removes a detected hit"; Forget This makes hits grey, it removes none."""
    field(page, names, *REFINE[what])
    settle(page)
    before = times(page, names)
    key(page, names[0], 0, mark)
    page.wait_for_timeout(800)
    settle(page)
    return before, times(page, names)


@pytest.mark.xfail(strict=True, reason=FOUND + "Learn This and Forget This remove hits when the refine window changed since the last analysis")
@pytest.mark.parametrize("mark", MARK)
@pytest.mark.parametrize("what", list(REFINE))
def test_learn_this_keeps_every_hit_after_a_changed_refine_window(plain_row, what, mark):
    page, names = plain_row
    before, after = learn_this_after(page, names, what, mark)
    assert after == before


@pytest.mark.xfail(strict=True, reason=FOUND + "Learn This and Forget This remove hits when the refine window changed since the last analysis")
@pytest.mark.parametrize("mark", MARK)
@pytest.mark.parametrize("what", list(REFINE))
def test_standalone_learn_this_keeps_every_hit_after_a_changed_refine_window(app, make_project, tmp_path, what, mark):
    names = [NAMES[0]]
    open_project(app, build(make_project, tmp_path, names))
    analyse(app)
    sens150(app)
    settle(app)
    inspect_track(app, names[0])
    before, after = learn_this_after(app, names, what, mark)
    assert after == before


def test_learn_this_keeps_every_hit_with_the_window_of_the_analysis(plain_row):
    """The plant check of the two tests above."""
    page, names = plain_row
    before = times(page, names)
    key(page, names[0], 0, "K")
    page.wait_for_timeout(800)
    settle(page)
    assert times(page, names) == before and all(len(v) == 14 for v in before.values())


def test_the_checks_of_the_table_fire_on_a_planted_fault(row, tmp_path):
    page, names = row
    good = snapshot(page, names)
    assert page_differs(page, names, good) == []
    assert export_differs(page, names, tmp_path, good) == []
    assert all(not w for w in diff(good, snapshot(page, names)).values())
    # the page differs from the store
    page.evaluate("n => { S.events[n][0].v = 1; S.tracks[n].note = 99; S.tracks[n].params.vel_lo_db = -11; }", names[1])
    found = " | ".join(page_differs(page, names, good))
    assert "v page 1" in found and "note page 99" in found and "params.vel_lo_db page -11" in found, found
    # one stored hit moves by one sample: the store diff and the export comparison see it
    sid = page.evaluate("() => S.sid")
    events = [dict(e) for e in good[names[1]]["events"]]
    sr = page.evaluate("n => S.tracks[n].sr", names[1])
    events[0]["t"] += 1 / sr
    invoke(page, "events_set", sid=sid, name=names[1], events=events)
    now = snapshot(page, names)
    assert "hits" in diff(good, now)[names[1]] and not diff(good, now)[names[0]]
    found = export_differs(page, names, tmp_path, good)
    assert len(found) == 1 and found[0].startswith(names[1] + ":"), found
