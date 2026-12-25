"""#904: a setting of a DAW row reaches every audio file of the row, all files or none, as one undo step. The cases that the row hunt
does not hold: Split flams, the detection method, the Learn threshold and Auto, the loudness fields, the note, and one file."""
import pytest

from app_support import inspect_track, open_project
from row_hunt_support import (NAMES, build, close_row, diff, open_row, own_settings, page_differs, rows, settle, snapshot)
from test_row_hunt import field, key, select_hit
from test_row_hunt_faults import REFUSE
from test_row_hunt_more import analyse_all, count_analyses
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


def mark_hit(page, name, k):
    page.evaluate("() => { S.undo = []; S.redo = []; }")
    key(page, name, 1, k)
    page.wait_for_timeout(800)
    settle(page)


def marks_of(page, names, marked_name):
    """{file: True when it holds the mark of `marked_name` (its own mark, or the copy of it)}."""
    now = snapshot(page, names)
    learn = {n: now[n]["learn"] or {} for n in names}
    return {n: bool(learn[n].get("marks")) if n == marked_name else any(x.get("from") == marked_name for x in learn[n].get("row") or [])
            for n in names}


@pytest.mark.parametrize("mark", ["K", "Shift+K"])
def test_learn_on_a_hit_of_any_file_reaches_every_file_as_one_step(plain_row, mark):
    page, names = plain_row
    for marked_name in names[1:]:
        before = snapshot(page, names)
        mark_hit(page, marked_name, mark)
        assert marks_of(page, names, marked_name) == {n: True for n in names}, marked_name
        assert page.evaluate("() => S.undo.length") == 1
        assert page_differs(page, names) == []
        undo(page)
        assert {n: w for n, w in diff(before, snapshot(page, names)).items() if w} == {}, marked_name


@pytest.mark.parametrize("mark", ["K", "Shift+K"])
def test_a_refused_learn_copy_of_a_later_file_changes_no_file(plain_row, mark):
    page, names = plain_row
    for marked_name in names[1:]:
        refused = [n for n in names if n != marked_name][-1]   # the last file that gets the copy
        before = snapshot(page, names)
        page.evaluate("() => { window.__real = window.__real || B.learnAdopt; B.learnAdopt = window.__real; }")
        page.evaluate(REFUSE, ["learnAdopt", refused])
        mark_hit(page, marked_name, mark)
        assert page.evaluate("window.__refused") >= 1
        assert {n: w for n, w in diff(before, snapshot(page, names)).items() if w} == {}, marked_name
        assert page.evaluate("() => S.undo.length") == 0
        assert page_differs(page, names) == []


def test_a_selected_file_that_a_new_row_takes_in_selects_the_row(plain_row):
    """The DAW puts a second track onto the first one while the second one is selected: the Inspector shows the row, and its
    settings reach every file."""
    page, names = plain_row
    apart = rows(names, gen=2)
    apart["rows"] = [{"id": f"q{k + 1}", "name": f"Drums {k + 1}", "srcs": [n], "clips": [apart["rows"][0]["clips"][k]]} for k, n in enumerate(names)]
    page.evaluate("p => HT.take(p)", apart)
    inspect_track(page, names[1])
    page.evaluate("p => HT.take(p)", rows(names, gen=3))
    page.wait_for_function("n => S.selTrack === n && INS.name === n", arg=names[0])
    field(page, names, ".pRefineLo", "-5")
    settle(page)
    now = snapshot(page, names)
    assert {n: now[n]["params"].get("refine_lo_ms") for n in names} == {n: -5 for n in names}


@pytest.mark.parametrize("how", ["menu", "command"])
def test_re_analyze_of_the_track_analyses_every_file_of_the_row(plain_row, how):
    page, names = plain_row
    inspect_track(page, names[0])
    count_analyses(page)
    if how == "menu":
        page.locator(f'.track[data-name="{names[0]}"] .thead .tname').click(button="right")
        page.get_by_text("Re-analyze", exact=True).last.click()
    else:
        page.evaluate("() => { analyzeSelected(); }")
    ask = page.locator("#raKeep:visible, #confirmActions button[data-act='go']:visible")
    ask.first.click()
    page.wait_for_function("() => window.__analysed.length && !analysisRunning", timeout=90000)
    seen = " ".join(page.evaluate("window.__analysed"))
    assert [n for n in names if n not in seen] == [], seen
