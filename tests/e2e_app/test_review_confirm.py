"""#697: a doubtful hit looks different in the lanes (a dashed line in the warning colour, a hollow diamond in the spike
lane), Y confirms the selected doubtful hit and selects the next one, and a counter in the status bar shows "done / found".
The project is the one of the review queue test: 200 hits on two tracks, 10 of them planted doubtful."""
from app_support import open_project
from test_review_queue import build, onsets, KICK_RESCUE
from test_subtracks import js

WARN = (232, 197, 71)


def counter(page):
    return js(page, "() => { const e = document.querySelector('#stReview'); return e.classList.contains('hidden') ? null : e.textContent; }")


def wait_counter(page, text):
    page.wait_for_function("s => { const e = document.querySelector('#stReview'); return !e.classList.contains('hidden') && e.textContent === s; }", arg=text)


def column(page, track, t):
    """The pixels of the spike lane at the hit line: {warn: pixels in the warning colour, lit: pixels not transparent}."""
    return js(page, """([track, t]) => {
      setView(t - 0.05, t + 0.05);
      drawHits(track);
      const c = rowOf(track).querySelector('.spike'), [W] = laneSize(c), k = c.width / W;
      const x = Math.round(Math.round(tToX(t, W)) * k), d = c.getContext('2d').getImageData(x - 1, 0, 3, c.height).data;
      let warn = 0, lit = 0;
      for (let i = 0; i < d.length; i += 4) if (d[i + 3] > 200) { lit++; if (Math.abs(d[i] - %d) < 12 && Math.abs(d[i + 1] - %d) < 12 && Math.abs(d[i + 2] - %d) < 12) warn++; }
      return {warn, lit};
    }""" % WARN, [track, t])


def test_a_doubtful_hit_looks_different_and_y_works_through_the_queue(app, make_project, tmp_path):
    open_project(app, build(make_project, tmp_path))
    wait_counter(app, "0 / 10")                                         # rated without a key: the draw asked the service
    t_doubt, t_sure = onsets()[10], onsets()[0]
    assert 10 in KICK_RESCUE
    d, s = column(app, "Kick In", t_doubt), column(app, "Kick In", t_sure)
    assert d["warn"] > 3 and s["warn"] == 0, (d, s)                       # the doubtful hit has the colour, the sure hit has not
    js(app, "() => { S.sel = null; setView(0, 2); updateStatus(); }")
    for k in range(1, 12):                                              # the first Y selects the first doubtful hit, ten more confirm one each
        app.keyboard.press("y")
        if 2 <= k <= 10:   # #762: the last confirmation (k = 11) hides the counter
            wait_counter(app, f"{k - 1} / 10")
    app.wait_for_function("() => document.querySelector('#stMsg').textContent === 'all doubtful hits reviewed'")
    app.wait_for_function("() => document.querySelector('#stReview').classList.contains('hidden')")   # #762: nothing open, no counter
    assert js(app, "(t) => rqState('Kick In', S.events['Kick In'].find(e => Math.abs(e.t - t) < 1e-6))", t_doubt) == "ok"
    assert column(app, "Kick In", t_doubt)["warn"] == 0                  # a confirmed hit looks like a sure one
    app.keyboard.press("d")
    app.wait_for_function("() => document.querySelector('#stMsg').textContent === 'no doubtful hits'")


# ---------- #706: the confirmation stays with the hit ----------
import hashlib
import json

from app_support import edits_done, ex_run, export_dialog, inspect_track, invoke
from test_export_dialog import clear_exports
from test_host_page import host_open


def confirm_first(page, n):
    """Y until n doubtful hits are confirmed (the first Y only selects the first doubtful hit)."""
    js(page, "() => { S.sel = null; setView(0, 2); updateStatus(); }")
    page.keyboard.press("y")
    for k in range(1, n + 1):
        page.keyboard.press("y")
        wait_counter(page, f"{k} / 10")
    edits_done(page)


def stored(page, sid, track="Kick In"):
    return invoke(page, "events_get", sid=sid, name=track)["events"]


def reviewed_times(page, sid):
    """[(track, t)] of the hits the project stores as confirmed."""
    return [(n, e["t"]) for n in ("Kick In", "Snare Top") for e in stored(page, sid, n) if e.get("reviewed")]


def test_a_confirmation_is_saved_with_the_project_and_survives_close_and_open(app, make_project, tmp_path):
    folder = build(make_project, tmp_path)
    sid = open_project(app, folder)
    wait_counter(app, "0 / 10")
    invoke(app, "project_save", sid=sid)
    assert "reviewed" not in next(folder.glob("*.drumspike")).read_text()      # no confirmation: no new field in the file
    confirm_first(app, 2)
    assert len(reviewed_times(app, sid)) == 2
    invoke(app, "project_save", sid=sid)
    assert next(folder.glob("*.drumspike")).read_text().count('"reviewed"') == 2
    want = sorted(reviewed_times(app, sid))
    invoke(app, "project_close", sid=sid, force=True)
    sid2 = open_project(app, folder)
    wait_counter(app, "2 / 10")                                                # the counter shows 2 confirmed
    assert sorted(reviewed_times(app, sid2)) == want
    states = js(app, "(hs) => hs.map(([n, t]) => rqState(n, S.events[n].find(x => Math.abs(x.t - t) < 1e-6)))", want)
    assert states == ["ok", "ok"], states                                      # the two hits draw as confirmed
    assert all(column(app, n, t)["warn"] == 0 for n, t in want)


def test_an_edit_makes_the_hit_doubtful_again_and_undo_and_redo_follow(app, make_project, tmp_path):
    sid = open_project(app, build(make_project, tmp_path))
    wait_counter(app, "0 / 10")
    confirm_first(app, 1)
    trk, t = reviewed_times(app, sid)[0]
    js(app, "([n, t]) => { S.sel = { track: n, index: S.events[n].findIndex(e => Math.abs(e.t - t) < 1e-6) }; nudgeSelected(2); }", [trk, t])
    edits_done(app)
    wait_counter(app, "0 / 9")                                                 # the moved hit is the engineer's own: out of the count, and its confirmation is gone
    assert reviewed_times(app, sid) == []
    js(app, "() => undo()")
    edits_done(app)
    wait_counter(app, "1 / 10")                                                # undo: the confirmation comes back with the old place
    assert reviewed_times(app, sid) == [(trk, t)]
    js(app, "() => redo()")
    edits_done(app)
    wait_counter(app, "0 / 9")
    assert reviewed_times(app, sid) == []


def export_hashes(folder):
    d = folder / "Exports"
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(d.iterdir()) if p.is_file()}


def undo_state(page):
    """(labels of the undo steps, labels of the redo steps), oldest first."""
    return js(page, "() => [S.undo.map(o => o.label), S.redo.map(o => o.label)]")


def undo_redo(page, what):
    js(page, f"() => {what}()")
    edits_done(page)


# ---------- #713: a confirmation is one undo step ----------
def check_undo_and_redo_of_a_confirmation(page, sid):
    wait_counter(page, "0 / 10")
    assert undo_state(page) == [[], []] and reviewed_times(page, sid) == []      # before the action: no step, no mark
    confirm_first(page, 1)
    trk, t = reviewed_times(page, sid)[0]
    step = ["Confirm Doubtful Hit"]
    assert undo_state(page) == [step, []]                                       # one confirmation, one step
    assert js(page, "() => undoTitles().undoTitle").startswith("Undo Confirm Doubtful Hit (")
    undo_redo(page, "undo")
    wait_counter(page, "0 / 10")
    assert reviewed_times(page, sid) == [] and undo_state(page) == [[], step]
    assert js(page, "([n, t]) => rqState(n, S.events[n].find(e => Math.abs(e.t - t) < 1e-6))", [trk, t]) == "doubt"
    assert js(page, "() => S.events[S.sel.track][S.sel.index].t") == t          # the undo selects the hit ...
    js(page, "() => { S.sel = null; }")                                         # ... and a selected hit draws in the selection colour
    assert column(page, trk, t)["warn"] > 3                                     # the hit looks doubtful again
    undo_redo(page, "redo")
    wait_counter(page, "1 / 10")
    assert reviewed_times(page, sid) == [(trk, t)] and undo_state(page) == [step, []]
    assert column(page, trk, t)["warn"] == 0


def test_a_confirmation_undoes_and_redoes(app, make_project, tmp_path):
    check_undo_and_redo_of_a_confirmation(app, open_project(app, build(make_project, tmp_path)))


def test_a_confirmation_undoes_and_redoes_on_the_plugin_page(host_app, make_project, tmp_path):
    host_open(host_app, build(make_project, tmp_path))
    check_undo_and_redo_of_a_confirmation(host_app, js(host_app, "() => S.sid"))


def test_every_confirmation_is_one_undo_step_of_its_own(app, make_project, tmp_path):
    sid = open_project(app, build(make_project, tmp_path))
    wait_counter(app, "0 / 10")
    confirm_first(app, 3)
    assert undo_state(app) == [["Confirm Doubtful Hit"] * 3, []]
    for left in (2, 1, 0):
        undo_redo(app, "undo")
        wait_counter(app, f"{left} / 10")
        assert len(reviewed_times(app, sid)) == left
    assert undo_state(app)[0] == []
    # two Y on the same hit, the second before the first has its answer: one step
    js(app, "async () => { await reviewStep(1); await Promise.all([reviewOk(), reviewOk()]); }")
    edits_done(app)
    wait_counter(app, "1 / 10")
    assert undo_state(app)[0] == ["Confirm Doubtful Hit"]


def export_with_audio_spikes(page):
    """MIDI, synthetic spikes and audio spikes (#713) through the Export dialog."""
    export_dialog(page, formats=("midi", "spikes"), go=False)
    page.locator("#exSpikeBoth").check()
    ex_run(page)
    page.click("#exCancel")
    page.wait_for_function("() => document.querySelector('#exportModal').classList.contains('hidden')")


def test_a_confirmation_changes_no_export_byte(app, make_project, tmp_path):
    folder = build(make_project, tmp_path)
    sid = open_project(app, folder)
    wait_counter(app, "0 / 10")
    export_with_audio_spikes(app)
    before = export_hashes(folder)
    assert any("audio" in n.lower() for n in before), before                  # MIDI, spike and audio spike files
    assert len(before) >= 5, before
    clear_exports(folder)
    confirm_first(app, 3)
    assert len(reviewed_times(app, sid)) == 3
    export_with_audio_spikes(app)
    assert export_hashes(folder) == before                                     # byte-identical with confirmations
    # the check can fail: an edit of a hit changes the export, so the comparison sees a difference
    clear_exports(folder)
    js(app, "() => { S.sel = { track: 'Kick In', index: 3 }; nudgeSelected(480); }")
    edits_done(app)
    export_with_audio_spikes(app)
    assert export_hashes(folder) != before


# ---------- #913: the confirmation stays through a settings change ----------
def analyze(page):
    page.wait_for_function("() => !analysisRunning")


def confirmed(page, sid):
    """The times of the stored confirmed hits of the kick; the page shows the same ones."""
    want = [e["t"] for e in stored(page, sid) if e.get("reviewed")]
    assert js(page, "() => S.events['Kick In'].filter(e => e.reviewed).map(e => e.t)") == want
    return want


def test_a_confirmation_stays_through_a_sensitivity_change_and_a_reanalyze(app, make_project, tmp_path):
    sid = open_project(app, build(make_project, tmp_path))
    wait_counter(app, "0 / 10")
    js(app, "() => runAnalysis(S.order, false)")   # the run keeps the candidates that a re-pick needs
    analyze(app)
    times = [e["t"] for e in stored(app, sid)]
    for i in (3, 5):
        assert invoke(app, "events_edit", sid=sid, name="Kick In", ops=[{"op": "review", "index": i, "reviewed": True}])["toggled"] == 1
    invoke(app, "events_edit", sid=sid, name="Kick In", ops=[{"op": "move", "index": 8, "t": times[8] + 0.003}])
    js(app, "async () => { S.events['Kick In'] = normEvents(await B.events(S.sid, 'Kick In')); S.events['Kick In'].forEach(e => e.id = newId()); }")
    assert confirmed(app, sid) == [times[3], times[5]]

    inspect_track(app, "Kick In")
    app.locator("#insParams .pSens").fill("60")   # fill sends input and ONE change: one stored re-pick
    app.locator("#insParams .pSens").dispatch_event("change")
    app.wait_for_function("() => !hgRepickBusy()")
    assert stored_sensitivity(app, sid) == 60
    assert confirmed(app, sid) == [times[3], times[5]]

    js(app, "() => startAnalysisGo(['Kick In'])")
    app.click("#raKeep")   # the moved hit is edited, so the Keep dialog opens
    analyze(app)
    edits_done(app)
    app.wait_for_function("() => S.events['Kick In'].some(e => e.reviewed)")
    assert confirmed(app, sid) == [times[3], times[5]]


def stored_sensitivity(page, sid):
    return invoke(page, "tracks_get", sid=sid)["tracks"]["Kick In"]["params"].get("sensitivity")


# ---------- #918: the confirmation stays through a Re-analyze that shows no Keep dialog ----------
def test_a_confirmation_stays_through_a_reanalyze_with_no_edited_hit(app, make_project, tmp_path):
    sid = open_project(app, build(make_project, tmp_path))
    wait_counter(app, "0 / 10")
    js(app, "() => runAnalysis(S.order, false)")
    analyze(app)
    times = [e["t"] for e in stored(app, sid)]
    for i in (3, 5):
        assert invoke(app, "events_edit", sid=sid, name="Kick In", ops=[{"op": "review", "index": i, "reviewed": True}])["toggled"] == 1
    js(app, "async () => { S.events['Kick In'] = normEvents(await B.events(S.sid, 'Kick In')); S.events['Kick In'].forEach(e => e.id = newId()); }")
    assert confirmed(app, sid) == [times[3], times[5]]

    # the whole track: the plain question, no Keep dialog
    js(app, "() => { window.__old = S.events['Kick In']; startAnalysisGo(['Kick In']); }")
    app.click("#confirmActions [data-act=go]")
    app.wait_for_function("() => !analysisRunning && S.events['Kick In'] !== window.__old && S.events['Kick In'].length")
    assert app.locator("#reanalyzeModal").is_hidden()
    assert confirmed(app, sid) == [times[3], times[5]]

    # a range: it runs at once
    js(app, "([a, b]) => { LN.sel = { track: 'Kick In', t0: a, t1: b }; reanalyzeSelected(); }", [times[3] - 0.05, times[5] + 0.05])
    app.wait_for_function("() => S.undo.some(o => o.type === 'reanalyze')")
    assert app.locator("#reanalyzeModal").is_hidden()
    assert confirmed(app, sid) == [times[3], times[5]]
