"""#904: a setting of a DAW row reaches every audio file of the row, all files or none, as one undo step. The cases that the row hunt
does not hold: Split flams, the detection method, the Learn threshold and Auto, the loudness fields, the note, and one file."""
import pytest

from app_support import inspect_track, open_project
from row_hunt_support import (NAMES, build, close_row, diff, open_row, own_settings, page_differs, settle, snapshot)
from test_row_hunt import field, key, select_hit
from test_row_hunt_faults import REFUSE
from test_row_hunt_more import analyse_all
from test_subtracks import analyse


@pytest.fixture(params=[2, 3], ids=["2files", "3files"])
def row(host_app, make_project, tmp_path, request):
    names = open_row(host_app, make_project, tmp_path, request.param)
    own_settings(host_app, names)
    yield host_app, names
    close_row(host_app)


@pytest.fixture(params=[2, 3], ids=["2files", "3files"])
def plain_row(host_app, make_project, tmp_path, request):
    names = open_row(host_app, make_project, tmp_path, request.param)
    yield host_app, names
    close_row(host_app)


@pytest.mark.parametrize("cls,value,key_,want", [(".pFlam", False, "flam_split", False), (".pDetector", "", "detector", "builtin")],
                         ids=["split-flams", "detection-method"])
def test_split_flams_and_the_detection_method_reach_every_file(row, cls, value, key_, want):
    page, names = row
    inspect_track(page, names[0])
    page.select_option("#insRoleSel", "snare")   # the box Split flams shows on a snare track only
    page.wait_for_timeout(800)
    settle(page)
    field(page, names, cls, value)
    settle(page)
    analyse_all(page)
    now = snapshot(page, names)
    assert {n: now[n]["params"].get(key_) for n in names} == {n: want for n in names}


def undo(page):
    page.evaluate("() => { undo(); }")
    page.wait_for_timeout(300)
    settle(page)


def marked(page, names, i):
    """Forget This on a hit of file i of the row, then the Inspector of the row."""
    key(page, names[i], 1, "Shift+K")
    page.wait_for_timeout(800)
    settle(page)
    inspect_track(page, names[0])
    page.evaluate("() => { S.undo = []; S.redo = []; }")


def learn_values(page, names, k):
    now = snapshot(page, names)
    return {n: (now[n]["learn"] or {}).get(k) for n in names}


def test_the_learn_threshold_and_auto_reach_every_file_as_one_step_each(plain_row):
    page, names = plain_row
    marked(page, names, 0)
    before = snapshot(page, names)
    page.evaluate("n => lnHistSetThreshold(n, 0.6)", names[0])
    settle(page)
    assert learn_values(page, names, "threshold") == {n: 0.6 for n in names}
    assert learn_values(page, names, "auto") == {n: False for n in names}
    assert page.evaluate("() => S.undo.length") == 1
    page.evaluate("() => document.querySelector('#insParams .lnAuto').click()")
    settle(page)
    assert learn_values(page, names, "auto") == {n: True for n in names}
    assert page.evaluate("() => S.undo.length") == 2
    undo(page)
    assert learn_values(page, names, "auto") == {n: False for n in names}
    undo(page)
    assert {n: w for n, w in diff(before, snapshot(page, names)).items() if w} == {}
    assert page_differs(page, names) == []


def test_learn_filter_off_reaches_every_file_when_the_first_one_holds_copies_only(plain_row):
    page, names = plain_row
    marked(page, names, 1)   # a mark of the second file is not copied by itself
    page.evaluate("() => lnApplyRow()")   # the link Apply of the status line
    page.wait_for_timeout(800)
    settle(page)
    now = snapshot(page, names)
    assert not now[names[0]]["learn"]["marks"] and now[names[0]]["learn"]["row"], "the first file holds copies only"
    page.evaluate("() => { S.undo = []; S.redo = []; }")
    box = page.locator("#insParams .lnFilterBox")
    assert box.is_enabled() and box.is_checked()
    box.click()
    page.wait_for_timeout(800)
    settle(page)
    assert learn_values(page, names, "on") == {n: False for n in names}
    assert page.evaluate("() => S.undo.length") == 1
    assert page_differs(page, names) == []


def test_the_menu_item_learn_filter_acts_on_every_file_with_a_hit_of_the_second_file_selected(plain_row):
    page, names = plain_row
    marked(page, names, 0)
    select_hit(page, names[1], 0)
    page.evaluate("() => { learnFilter(); }")
    page.wait_for_timeout(800)
    settle(page)
    assert learn_values(page, names, "on") == {n: False for n in names}
    assert page.evaluate("() => S.undo.length") == 1


def test_a_refused_learn_filter_change_changes_no_file(plain_row):
    page, names = plain_row
    marked(page, names, 0)
    before = snapshot(page, names)
    page.evaluate(REFUSE, ["learnSet", names[-1]])
    page.locator("#insParams .lnFilterBox").click()
    page.wait_for_timeout(800)
    settle(page)
    assert page.evaluate("window.__refused") >= 1
    assert {n: w for n, w in diff(before, snapshot(page, names)).items() if w} == {}
    assert page.evaluate("() => S.undo.length") == 0
    assert page_differs(page, names) == []


LOUD = {".pVLo": ("vel_lo_db", -20), ".pVHi": ("vel_hi_db", -1), ".pVCut": ("vel_cut_db", -25)}


@pytest.mark.parametrize("cls", list(LOUD), ids=["floor", "ceiling", "cut"])
def test_a_loudness_field_changes_that_value_only_in_the_other_files(row, cls):
    page, names = row
    k, value = LOUD[cls]
    before = snapshot(page, names)
    field(page, names, cls, str(value))
    settle(page)
    now = snapshot(page, names)
    for n in names:
        keys = ("vel_lo_db", "vel_hi_db", "vel_cut_db")
        want = {x: value if x == k else before[n]["params"][x] for x in keys}
        assert {x: now[n]["params"][x] for x in keys} == want, n
    assert page.evaluate("() => S.undo.length") == 1
    undo(page)
    assert {n: w for n, w in diff(before, snapshot(page, names)).items() if w} == {}


def test_a_floor_above_the_ceiling_of_another_file_changes_no_file(row):
    """Kick Out has its ceiling at -9 dB (row_hunt_support.OWN); the first file of the row has it at -6 dB."""
    page, names = row
    last = names[-1]
    top = snapshot(page, names)[last]["params"]["vel_hi_db"]
    floor = int(top) + 1 if len(names) == 3 else None
    if floor is None:   # the second file has its ceiling above the first one: give it a low one
        page.evaluate("""async n => { const p = S.tracks[n].params; p.vel_hi_db = -12; await B.velocitySet(S.sid, n, p.vel_lo_db, -12, p.vel_cut_db, []); }""", last)
        floor = -11
    before = snapshot(page, names)
    steps = page.evaluate("() => S.undo.length")
    field(page, names, ".pVLo", str(floor))
    settle(page)
    assert {n: w for n, w in diff(before, snapshot(page, names)).items() if w} == {}
    assert page.evaluate("() => S.undo.length") == steps
    assert "floor" in page.locator("#stMsg").inner_text()
    assert page.locator("#insParams .pVLo").input_value() != str(floor)


def test_a_midi_note_of_a_row_is_one_undo_step(row):
    page, names = row
    before = snapshot(page, names)
    field(page, names, ".pNoteNum", "40")
    settle(page)
    assert {n: snapshot(page, names)[n]["note"] for n in names} == {n: 40 for n in names}
    assert page.evaluate("() => S.undo.length") == 1
    undo(page)
    assert {n: w for n, w in diff(before, snapshot(page, names)).items() if w} == {}
    assert page_differs(page, names) == []


def test_one_file_sends_the_same_service_calls_as_before(app, make_project, tmp_path):
    names = [NAMES[0]]
    open_project(app, build(make_project, tmp_path, names))
    analyse(app)
    inspect_track(app, names[0])
    settle(app)
    app.evaluate("""() => { window.__calls = [];
      for (const fn of ['setNote', 'paramsSet', 'setEvents', 'velocitySet', 'repick', 'learnSet']) {
        const real = B[fn]; B[fn] = (...a) => { window.__calls.push(fn); return real(...a); }; } }""")
    for cls, value in ((".pGap", "50"), (".pRefine", False)):
        field(app, names, cls, value)
    settle(app)
    assert app.evaluate("window.__calls") == []
    field(app, names, ".pNoteNum", "40")
    settle(app)
    assert app.evaluate("window.__calls") == ["setNote"]
    assert app.evaluate("() => S.undo.length") == 0
