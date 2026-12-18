"""#775: the independent export checker (tools/check_exports.py) follows the app's mark policy,
accepts the steps of a tempo-map export and reads the single-file MIDI export.

The checker keeps its own copy of the `is_out` rule (it imports no project code). The first group
pins that copy against crates/app/src/policy.rs and the shared truth table. The second group
exports marked hits, tempo maps and single files through the app's own commands and holds the
checker to pass the right export and FAIL the same export with one planted fault.
"""
import itertools
import json
import os
import re
import shutil
import sys
from pathlib import Path

import mido
import numpy as np
import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT / "apps" / "desktop" / "selftest"))
import check_exports  # noqa: E402
from make_project import build_project  # noqa: E402
from test_exports import answer, drum, ev, problems, run_steps, write_wav  # noqa: E402

POLICY_RS = (ROOT / "crates" / "app" / "src" / "policy.rs").read_text()
TABLE = json.loads((ROOT / "tests" / "fixtures" / "event-policy" / "table.json").read_text())


# ---------------------------------------------------------------- the copy of is_out, pinned

def rust_mark_keys():
    """{enum name: event key} read from `Mark::key` in policy.rs."""
    keys = dict(re.findall(r'Mark::(\w+) => "(\w+)",', POLICY_RS))
    assert len(keys) == 11, keys     # every mark of `Mark::ALL`; a new mark must enter this test
    return keys


def rust_rule():
    """(out marks, keep key, user-out key) read from policy.rs: `OUT_MARKS` and the body of `is_out`."""
    keys = rust_mark_keys()
    out = re.search(r"const OUT_MARKS: \[Mark; \d+\] = \[([^\]]*)\];", POLICY_RS).group(1)
    out_marks = tuple(keys[m] for m in re.findall(r"Mark::(\w+)", out))
    body = re.search(r"pub fn is_out\(e: &Value\) -> bool \{\s*(.*?)\s*\}\n", POLICY_RS, re.S).group(1)
    # the shape this copy implements: the user's out mark, or (no keep and any automatic mark)
    assert re.sub(r"\s+", " ", body) == (
        "is_marked(e, Mark::Deactivated) || (!is_marked(e, Mark::Keep) && "
        "OUT_MARKS.iter().any(|&m| is_marked(e, m)))"), body
    return out_marks, keys["Keep"], keys["Deactivated"]


def test_the_checkers_copy_of_is_out_names_the_policys_marks():
    out_marks, keep, user_out = rust_rule()
    assert set(check_exports.OUT_MARKS) == set(out_marks) == {"cut", "bleed", "filtered"}
    assert (check_exports.KEEP_MARK, check_exports.USER_OUT_MARK) == (keep, user_out)


def test_the_checkers_is_out_agrees_with_the_policy_for_every_combination_of_marks():
    """Every subset of the 11 marks of the policy (2048 events): the rule is the Rust rule on keys read
    from policy.rs; the count is printed by the assert and must not be 0."""
    keys = list(rust_mark_keys().values())
    out_marks, keep, user_out = rust_rule()
    checked = out_count = 0
    for r in range(len(keys) + 1):
        for subset in itertools.combinations(keys, r):
            event = {"t": 1.0, "v": 100, **{k: True for k in subset}}
            want = user_out in subset or (keep not in subset and any(m in subset for m in out_marks))
            assert check_exports.is_out(event) == want, subset
            checked += 1
            out_count += want
    assert checked == 2048 and 0 < out_count < checked


@pytest.mark.parametrize("row", TABLE["rows"], ids=[r["name"] for r in TABLE["rows"]])
def test_the_checkers_is_out_agrees_with_the_shared_truth_table(row):
    if "Rust strips" in row["name"]:
        # a state no document holds: the app strips the out mark when a hit is edited, so no export
        # sees it; the table row describes the page's guard, not the export rule
        pytest.skip("the app strips this state before any export")
    assert check_exports.is_out(row["event"]) is row["out"]


@pytest.mark.parametrize("off", [False, None, 1, "true", [True], {}])
def test_a_mark_counts_only_as_true(off):
    """The policy reads a mark as on only for the JSON value `true` (R4)."""
    for key in ("cut", "bleed", "filtered", "deactivated"):
        assert check_exports.is_out({"t": 1.0, key: off}) is False


# ---------------------------------------------------------------- marked hits through the app

SR = 48_000
IDX = [1_000, 5_000, 9_000, 13_000, 17_000, 21_000, 25_000, 29_000, 33_000]
MARKS = [{}, {"bleed": True}, {"filtered": True}, {"deactivated": True}, {"cut": True},
         {"cut": True, "keep": True}, {"deactivated": True, "keep": True}, {"bleed": False}, {}]
# out: bleed, filtered, deactivated, cut, deactivated+keep (the user's out wins); in: plain, keep over cut,
# `bleed: false`
IN = [i for i, m in enumerate(MARKS) if not check_exports.is_out(m)]


def marked_events():
    return [ev(i, SR, v=60 + k, **m) for k, (i, m) in enumerate(zip(IDX, MARKS))]


def marked_session(tmp, mode="per_track", tempo_map=None):
    """Two tracks (the marked one and a plain one), exported with Export All; (folder, answer)."""
    a = Path(tmp) / "audio"
    a.mkdir()
    kick = write_wav(a / "Kick In.wav", drum(SR, 2, IDX), SR, "pcm24")
    snare = write_wav(a / "Snare.wav", drum(SR, 2, IDX[:4]), SR, "pcm16")
    pdir = Path(build_project(tmp, "Marked", [
        ("Kick In", kick, "kick", 36, marked_events()),
        ("Snare", snare, "snare", 38, [ev(i, SR) for i in IDX[:4]])]))
    steps = [{"cmd": "project_open", "args": {"path": str(pdir)}}]
    if tempo_map:
        steps.append({"cmd": "tempo_map_set", "args": {"sid": "$sid", "map": tempo_map}})
    steps += [{"cmd": "export_all", "args": {"sid": "$sid", "midi_mode": mode}},
              {"cmd": "project_save", "args": {"sid": "$sid"}}]
    res = answer(run_steps(steps, tmp), "export_all")
    assert res["errors"] == [], res
    return pdir, res


def copy_of(pdir, tmp_path):
    copy = tmp_path / "copy"
    shutil.copytree(pdir, copy)
    doc_path = copy / "Marked.drumspike"
    doc = json.loads(doc_path.read_text())
    for tr in doc["tracks"].values():   # the copy points at the same audio
        tr["source"]["relative"] = os.path.relpath(tr["source"]["path"], copy)
    doc_path.write_text(json.dumps(doc))
    return copy, doc_path


@pytest.fixture(scope="module")
def marked(tmp_path_factory):
    return marked_session(tmp_path_factory.mktemp("marked"))


def test_a_session_with_bleed_filtered_and_deactivated_hits_passes(marked):
    pdir, res = marked
    rep = check_exports.check_project(pdir, res)
    assert problems(rep) == []
    r = rep["tracks"]["Kick In"]
    assert r["hits"] == len(IN) == 4 and r["cut"] == 5 and r["midi"]["checked"] == 4
    assert rep["checked"]["left_out_by_policy"] == 5 and rep["checked"]["midi_notes"] == 8
    notes = check_exports.midi_notes(pdir / "Exports" / "Kick In_spike.mid")[3]
    assert [n["velocity"] for n in notes] == [60 + k for k in IN]


@pytest.mark.parametrize("hit", [1, 2, 3, 4, 6], ids=["bleed", "filtered", "deactivated", "cut", "deactivated+keep"])
def test_fault_a_marked_hit_that_is_exported_wrongly_fails(marked, tmp_path, hit):
    """The document says the hit is out (its mark is on); the export holds it: the same state as an
    export that lets a marked hit through. The checker finds it by the note count."""
    pdir, res = marked
    copy, doc_path = copy_of(pdir, tmp_path)
    assert problems(check_exports.check_project(copy, res)) == []
    doc = json.loads(doc_path.read_text())
    # the export wrongly holds the hit: the document, read back, shows the hit as in (no mark)
    doc["tracks"]["Kick In"]["events"][hit] = ev(IDX[hit], SR, v=60 + hit)
    doc_path.write_text(json.dumps(doc))
    found = problems(check_exports.check_project(copy, res))
    assert any("MIDI: 4 notes for 5 hits" in p for p in found), found


@pytest.mark.parametrize("hit", [0, 5, 7], ids=["plain", "keep over cut", "bleed false"])
def test_fault_a_hit_that_leaves_the_export_wrongly_fails(marked, tmp_path, hit):
    pdir, res = marked
    copy, doc_path = copy_of(pdir, tmp_path)
    doc = json.loads(doc_path.read_text())
    doc["tracks"]["Kick In"]["events"][hit]["deactivated"] = True
    doc_path.write_text(json.dumps(doc))
    found = problems(check_exports.check_project(copy, res))
    assert any("MIDI: 4 notes for 3 hits" in p for p in found), found


# ---------------------------------------------------------------- a tempo map with steps (M4)

# 124 BPM with steps 117, 131.5 and 92: whole-microsecond tempos (513,... us) that differ from the exact
# ones, so the step tick read back through the file is off by more than half a tick (the old M4 failed)
STEP_MAP = {"bpm": 124.0, "steps": [{"t": 9.0, "bpm": 117.0}, {"t": 21.0, "bpm": 131.5}, {"t": 33.0, "bpm": 92.0}],
            "meter": [4, 4], "changes": [{"bar": 12, "meter": [3, 4]}], "bar1_s": 0.3}


def map_session(tmp):
    a = Path(tmp) / "audio"
    a.mkdir()
    idx = [int(i) for i in np.linspace(777, 44 * SR + 13, 80)]
    wav = write_wav(a / "Kick In.wav", drum(SR, 45, idx), SR, "pcm24")
    pdir = Path(build_project(tmp, "Map", [("Kick In", wav, "kick", 36, [ev(i, SR) for i in idx])]))
    steps = [{"cmd": "project_open", "args": {"path": str(pdir)}},
             {"cmd": "tempo_map_set", "args": {"sid": "$sid", "map": STEP_MAP}},
             {"cmd": "export_all", "args": {"sid": "$sid"}}, {"cmd": "project_save", "args": {"sid": "$sid"}}]
    res = answer(run_steps(steps, tmp), "export_all")
    assert res["errors"] == [], res
    return pdir, res


@pytest.fixture(scope="module")
def mapped(tmp_path_factory):
    return map_session(tmp_path_factory.mktemp("map"))


def test_a_tempo_map_export_with_steps_passes_m4(mapped):
    pdir, res = mapped
    rep = check_exports.check_project(pdir, res)
    assert problems(rep) == []
    assert rep["checked"]["tempo_steps"] == 3 and rep["checked"]["midi_notes"] == 80
    assert rep["tracks"]["Kick In"]["steps_checked"] == 3


def shift_note(path, track_index, ticks, which=0):
    """Move the `which`-th note of MIDI track `track_index` (on and off) by `ticks`."""
    mid = mido.MidiFile(path)
    tr = mid.tracks[track_index]
    ons = [k for k, m in enumerate(tr) if m.type == "note_on" and m.velocity > 0]
    i = ons[which]
    tr[i].time += ticks
    if i + 1 < len(tr):
        tr[i + 1].time -= ticks
    mid.save(path)


def test_fault_a_map_export_with_one_note_moved_by_3_ticks_fails(mapped, tmp_path):
    pdir, res = mapped
    copy = tmp_path / "copy"
    shutil.copytree(pdir, copy)
    assert problems(check_exports.check_project(copy, res)) == []
    shift_note(copy / "Exports" / "Kick In_spike.mid", 1, 3, which=40)
    found = problems(check_exports.check_project(copy, res))
    assert any("samples from the hit" in p for p in found), found


def test_fault_a_step_moved_by_3_ticks_fails_m4(mapped, tmp_path):
    """The widened M4 tolerance is the round-trip bound, not a free pass: a step 3 ticks off fails."""
    pdir, res = mapped
    copy = tmp_path / "copy"
    shutil.copytree(pdir, copy)
    mid = mido.MidiFile(copy / "Exports" / "Kick In_spike.mid")
    tr = mid.tracks[0]
    steps = [k for k, m in enumerate(tr) if m.type == "set_tempo"][1:]
    tr[steps[1]].time += 3
    k = next(k for k in range(steps[1] + 1, len(tr)) if tr[k].time >= 3)
    tr[k].time -= 3
    mid.save(copy / "Exports" / "Kick In_spike.mid")
    found = problems(check_exports.check_project(copy, res))
    assert any("tempo track: step 1" in p for p in found), found


# ---------------------------------------------------------------- the single-file MIDI export

@pytest.fixture(scope="module")
def single(tmp_path_factory):
    return marked_session(tmp_path_factory.mktemp("single"), mode="single", tempo_map=STEP_MAP)


def test_a_single_file_export_is_read_and_passes(single):
    pdir, res = single
    assert res["midi_file"].endswith("_drums.mid") and not list((pdir / "Exports").glob("*_spike.mid"))
    rep = check_exports.check_project(pdir, res)
    assert problems(rep) == []
    c = rep["checked"]
    assert c["midi_notes"] == 8 and c["left_out_by_policy"] == 5 and c["tempo_steps"] == 3
    assert rep["single_midi"]["tracks"] == 2
    assert rep["tracks"]["Kick In"]["midi"]["checked"] == 4


def single_copy(single, tmp_path):
    pdir, res = single
    copy, _ = copy_of(pdir, tmp_path)
    return copy, {**res, "midi_file": str(copy / "Exports" / Path(res["midi_file"]).name)}


def test_fault_a_single_file_with_one_wrong_tick_fails(single, tmp_path):
    copy, res = single_copy(single, tmp_path)
    assert problems(check_exports.check_project(copy, res)) == []
    kick = next(i for i, t in enumerate(mido.MidiFile(res["midi_file"]).tracks) if any(m.type == "track_name" and m.name == "Kick In" for m in t))
    shift_note(res["midi_file"], kick, 3, which=1)
    found = problems(check_exports.check_project(copy, res))
    assert any("samples from the hit" in p for p in found), found


def test_fault_a_single_file_with_a_note_on_the_wrong_track_fails(single, tmp_path):
    copy, res = single_copy(single, tmp_path)
    mid = mido.MidiFile(res["midi_file"])
    kick = next(t for t in mid.tracks if any(m.type == "track_name" and m.name == "Kick In" for m in t))
    for m in kick:
        if m.type == "track_name":
            m.name = "Snare"     # two MIDI tracks named alike: the Kick notes now count for the Snare
    mid.save(res["midi_file"])
    found = problems(check_exports.check_project(copy, res))
    assert found, "the checker missed notes on the wrong MIDI track"


def test_fault_a_single_file_that_holds_a_marked_hit_fails(single, tmp_path):
    copy, res = single_copy(single, tmp_path)
    doc_path = copy / "Marked.drumspike"
    doc = json.loads(doc_path.read_text())
    doc["tracks"]["Kick In"]["events"][1] = ev(IDX[1], SR, v=61)     # the bleed mark is gone: the hit is expected
    doc_path.write_text(json.dumps(doc))
    found = problems(check_exports.check_project(copy, res))
    assert any("MIDI: 4 notes for 5 hits" in p for p in found), found


def test_a_check_that_compared_nothing_fails(tmp_path):
    """Fail on 0: a single file whose tracks hold no notes while the document expects hits."""
    pdir, res = marked_session(tmp_path, mode="single")
    mid = mido.MidiFile(res["midi_file"])
    for t in mid.tracks:
        t[:] = [m for m in t if m.type not in ("note_on", "note_off")]
    mid.save(res["midi_file"])
    found = problems(check_exports.check_project(pdir, res))
    assert any("checked 0 MIDI notes although the document expects 8 hits" in p for p in found), found
