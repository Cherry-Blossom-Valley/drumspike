"""#587: a Learn rule acts on the whole DAW track (DAW plugin M1b14).

In a DAW one row of the page is one DAW track, and it can hold clips of several audio files. A Learn mark made in one clip is copied to the other audio
files of the row (the service command track_learn_adopt measures its examples on the audio of the file where it was made), so Learn This and Forget This
act on the whole track, and one action is ONE undo step (a group of the steps of the files). These tests start the page the way the plugin shell does
(GET /?host_mode=1) and send the rows the plugin sends. Every host-mode test has a standalone twin that proves the standalone page did not change, and
a fault run (HT.fault) that breaks the rule it tests. The fixture is synthetic: real hits (short attacks, loud) and bleed-like hits (long attacks,
softer) in two audio files. The design is docs/design/daw-plugin/m1b14-learn-row.md."""
import re

import pytest

from app_support import inspect_track, invoke, open_project
from helpers import synth_track, write_wav
from test_host_page import host_open
from test_subtracks import analyse

REAL = [0.5, 1.5, 2.5, 3.5]
BLEED = [1.0, 2.0, 3.0]
A, B = "Kick In", "Kick Sub"
DUR = 6.0


def build(make_project, tmp_path, tag="Row"):
    src = tmp_path / f"src_{tag}"
    src.mkdir()
    on = sorted(REAL + BLEED)
    specs = []
    for n in (A, B):
        x, _ = synth_track(on, DUR, gains_db=[-4.0 if t in REAL else -9.0 for t in on],
                           attacks_ms=[0.5 if t in REAL else 12.0 for t in on],
                           phases=[0.0 if t in REAL else 0.35 for t in on])
        specs.append((n, write_wav(src / f"{n}.wav", x), "kick", 36, None))
    return make_project.builder.build_project(tmp_path / f"projects_{tag}", tag, specs, "copied")


def rows(both=True, gen=1):
    """One DAW track with both files (the second 10 s later in the song), or two DAW tracks with one file each."""
    clip = lambda n, s: {"src": n, "a": 0.0, "b": DUR, "s": s, "k": 1.0}
    if both:
        return {"gen": gen, "song_end": 16.0, "gone": [], "rows": [{"id": "q1", "name": "Drums", "srcs": [A, B], "clips": [clip(A, 0.0), clip(B, 10.0)]}]}
    return {"gen": gen, "song_end": 16.0, "gone": [], "rows": [{"id": "q1", "name": "Drums", "srcs": [A], "clips": [clip(A, 0.0)]},
                                                               {"id": "q2", "name": "Drums 2", "srcs": [B], "clips": [clip(B, 10.0)]}]}


def sens150(page):
    inspect_track(page, A)
    page.locator("#insParams .pSens").fill("150")
    page.locator("#insParams .pSens").dispatch_event("change")
    page.wait_for_function("() => !hgRepickBusy()")
    page.evaluate("() => { if (document.activeElement && document.activeElement.blur) document.activeElement.blur(); }")


def take(page, p):
    page.evaluate("p => HT.take(p)", p)
    page.wait_for_function("() => !FR.raf && FR.flags === 0")


@pytest.fixture
def host(host_app, make_project, tmp_path):
    host_open(host_app, build(make_project, tmp_path))
    take(host_app, rows())
    analyse(host_app)
    sens150(host_app)
    yield host_app
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.fault = ''; HT.rebuild(); HT.paint(); }")


@pytest.fixture
def plain(app, make_project, tmp_path):
    open_project(app, build(make_project, tmp_path, "Twin"))
    analyse(app)
    sens150(app)
    # the sensitivity of the standalone page reaches one track only: bring the second track to the same state
    inspect_track(app, B)
    app.locator("#insParams .pSens").fill("150")
    app.locator("#insParams .pSens").dispatch_event("change")
    app.wait_for_function("() => !hgRepickBusy()")
    app.evaluate("() => { if (document.activeElement && document.activeElement.blur) document.activeElement.blur(); }")
    yield app


def idle(page):
    page.evaluate("() => DSLearn.idle()")


def hits(page, n):
    return page.evaluate("n => S.events[n].map(e => [e.t, !!e.filtered])", n)


def grey(page, n):
    return [t for t, f in hits(page, n) if f]


def near(ts, t, tol=0.03):
    return any(abs(x - t) <= tol for x in ts)


def mark(page, n, t, key):
    """Select the hit nearest to t of the file n (as a click does) and press K or Shift+K."""
    i = page.evaluate("([n, t]) => S.events[n].findIndex(e => Math.abs(e.t - t) < 0.03)", [n, t])
    assert i >= 0, f"no hit near {t} in {n}"
    page.evaluate("([n, i]) => { lnSetSel(null); S.sel = { track: n, index: i }; S.playhead = S.events[n][i].t; drawInfo(); }", [n, i])
    page.keyboard.press(key)
    idle(page)


def learn_of(page, sid, n):
    return invoke(page, "tracks_get", sid=sid)["tracks"][n].get("learn")


def top(page):
    return page.evaluate("() => { const o = S.undo[S.undo.length - 1]; return o ? [o.type, o.steps ? o.steps.map(x => x.track) : null, S.undo.length] : null; }")


def sid_of(page):
    return page.evaluate("() => S.sid")


def test_forget_this_on_one_clip_takes_the_same_kind_of_hit_out_of_the_other_audio_file_in_one_undo_step(host):
    sid = sid_of(host)
    before = {n: hits(host, n) for n in (A, B)}
    assert not grey(host, A) and not grey(host, B)
    n0 = host.evaluate("() => S.undo.length")
    mark(host, A, 1.0, "Shift+K")
    assert near(grey(host, A), 1.0), grey(host, A)
    assert near(grey(host, B), 1.0), "the other audio file of the DAW track follows the rule: " + str(grey(host, B))
    assert not any(near(grey(host, B), t, 0.005) for t in REAL), "no real hit goes"
    row = learn_of(host, sid, B)["row"]
    assert [(e["from"], e["kind"]) for e in row] == [(A, "not")] and learn_of(host, sid, B)["on"] is True
    assert top(host) == ["group", [A, B], n0 + 1], "one undo step that holds the step of each audio file"
    line, text = host.locator("#stMsg").inner_text(), host.locator("#stMsg").get_attribute("title")   # #823: the counts of the files are the tooltip
    assert "audio file 1:" in text and "audio file 2:" in text and "hits out of Drums" in text, text
    assert "audio file" not in line, line
    assert A not in text and B not in text and A not in line and B not in line, "the key of a file shows nowhere: " + text
    host.evaluate("() => undo()")
    host.wait_for_function("(n) => S.undo.length === n", arg=n0)
    idle(host)
    assert {n: hits(host, n) for n in (A, B)} == before, "one undo brings back the hits of both files"
    assert not (learn_of(host, sid, A) or {}).get("marks") and not (learn_of(host, sid, B) or {}).get("row")
    host.evaluate("() => redo()")
    try:
        host.wait_for_function("(n) => S.undo.length === n + 1", arg=n0, timeout=5000)
    except Exception:
        raise AssertionError("redo: " + host.locator("#stMsg").inner_text())
    idle(host)
    assert near(grey(host, B), 1.0) and near(grey(host, A), 1.0), "redo does both again"


def test_learn_this_acts_on_both_audio_files_in_one_undo_step(host):
    sid = sid_of(host)
    n0 = host.evaluate("() => S.undo.length")
    mark(host, A, 0.5, "K")
    for n in (A, B):
        l = learn_of(host, sid, n)
        assert l and (l["marks"] if n == A else l["row"]), n
    assert [(e["from"], e["kind"]) for e in learn_of(host, sid, B)["row"]] == [(A, "this")]
    assert top(host) == ["group", [A, B], n0 + 1]
    host.evaluate("() => undo()")
    host.wait_for_function("(n) => S.undo.length === n", arg=n0)
    idle(host)
    assert not (learn_of(host, sid, B) or {}).get("row")


def test_the_fault_run_no_fan_out_leaves_the_other_audio_file_alone(host):
    sid = sid_of(host)
    host.evaluate("() => { HT.fault = 'no-fan-out'; }")
    mark(host, A, 1.0, "Shift+K")
    assert near(grey(host, A), 1.0)
    assert not grey(host, B), "no-fan-out: only the file of the clip takes the rule"
    assert not (learn_of(host, sid, B) or {}).get("row")
    assert top(host)[0] == "learn", "a plain step"


def test_the_standalone_twin_marks_one_track_with_one_plain_undo_step_and_never_calls_adopt(plain):
    sid = sid_of(plain)
    calls = []
    plain.on("request", lambda r: calls.append(r.url.rsplit("/invoke/", 1)[1]) if "/invoke/" in r.url else None)
    n0 = plain.evaluate("() => S.undo.length")
    mark(plain, A, 1.0, "Shift+K")
    assert near(grey(plain, A), 1.0) and not grey(plain, B), "only the marked track changes"
    assert not (learn_of(plain, sid, B) or {}).get("row")
    assert top(plain) == ["learn", None, n0 + 1], "a plain step, no group"
    assert "track_learn_adopt" not in calls
    assert "audio file" not in plain.locator("#stMsg").inner_text()
    assert plain.evaluate("() => document.getElementById('hostLearnNote')") is None
    # the undo and redo of a plain Learn step: the result of lnApplyOp is nothing, as before the ticket
    assert plain.evaluate("() => lnApplyOp(S.undo[S.undo.length - 1], true) === undefined")
    idle(plain)
    assert not grey(plain, A)


def test_a_file_that_joins_the_track_later_does_not_follow_until_the_user_applies(host_app, make_project, tmp_path):
    host_open(host_app, build(make_project, tmp_path, "Join"))
    take(host_app, rows(both=False))
    analyse(host_app)
    sens150(host_app)
    sid = sid_of(host_app)
    mark(host_app, A, 1.0, "Shift+K")
    assert not grey(host_app, B) and top(host_app)[0] == "learn", "two DAW tracks: the rule is for the file of the clip"
    assert host_app.evaluate("() => document.getElementById('hostLearnNote')") is None
    # the clip of the second file moves to the same DAW track
    take(host_app, rows(both=True, gen=2))
    host_app.wait_for_function("() => document.getElementById('hostLearnNote')")
    note = host_app.locator("#hostLearnNote").inner_text()
    assert "audio file 2 of 2 of Drums has no copy of the Learn marks of this DAW track yet" in note and "Apply" in note, note   # #607: the hint names the file and the cause
    assert not grey(host_app, B), "nothing changes by itself"
    assert not (learn_of(host_app, sid, B) or {}).get("row")
    n0 = host_app.evaluate("() => S.undo.length")
    host_app.locator("#hostLearnNote a.hostLearnApply").click()
    idle(host_app)
    assert near(grey(host_app, B), 1.0), "Apply: the rule reaches the file"
    assert top(host_app) == ["learn", None, n0 + 1], top(host_app)   # one file to catch up: the plain step
    host_app.wait_for_function("() => !document.getElementById('hostLearnNote')")
    host_app.evaluate("() => undo()")
    idle(host_app)
    assert not grey(host_app, B)
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.fault = ''; HT.rebuild(); HT.paint(); }")


def test_a_failed_roll_back_step_of_a_group_undo_is_reported(host):
    msg = host.evaluate("""async () => {
      const mk = (t) => ({ type: "x", track: t });
      // the first step is applied, the second is refused, and the first cannot be taken back
      let n = 0;
      const apply2 = (s, rev) => { n++; if (n === 2) return false; if (n === 3) return false; return true; };
      const ok = await groupApplyOp({ steps: [mk("Kick In"), mk("Kick Sub")] }, false, apply2);
      return [ok, document.querySelector("#stMsg").textContent];
    }""")
    assert msg[0] is False
    assert "a step before it could not be taken back (Drums" in msg[1] or "could not be taken back" in msg[1], msg[1]
    # when the roll-back works the old text stays
    msg = host.evaluate("""async () => {
      let n = 0;
      const ok = await groupApplyOp({ steps: [{ type: "x", track: "Kick In" }, { type: "x", track: "Kick Sub" }] }, false, () => (++n === 2 ? false : true));
      return [ok, document.querySelector("#stMsg").textContent];
    }""")
    assert msg[0] is False and "the steps before it were taken back" in msg[1] and "could not" not in msg[1], msg[1]


def test_the_standalone_group_undo_message_is_the_one_of_before(plain):
    msg = plain.evaluate("""async () => {
      let n = 0;
      const ok = await groupApplyOp({ steps: [{ type: "x", track: "Kick In" }, { type: "x", track: "Kick Sub" }] }, true, () => (++n === 2 ? false : true));
      return [ok, document.querySelector("#stMsg").textContent];
    }""")
    assert msg[0] is False and msg[1] == "Undo: a step of Kick In was refused; the steps before it were taken back", msg[1]


def refine(page, lo):
    inspect_track(page, A)
    page.evaluate("v => { const f = document.querySelector('#insParams .pRefineLo'); f.value = v; f.dispatchEvent(new Event('change')); }", lo)


def test_the_refine_window_follows_the_row_in_one_undo_step(host):
    n0 = host.evaluate("() => S.undo.length")
    refine(host, -5)
    host.wait_for_function("([a, b]) => S.tracks[a].params.refine_lo_ms === -5 && S.tracks[b].params.refine_lo_ms === -5", arg=[A, B])
    assert top(host) == ["group", [A, B], n0 + 1]
    host.evaluate("() => undo()")
    host.wait_for_function("([a, b]) => S.tracks[a].params.refine_lo_ms !== -5 && S.tracks[b].params.refine_lo_ms !== -5", arg=[A, B])
    host.evaluate("() => { HT.fault = 'no-fan-out'; }")
    refine(host, -7)
    host.wait_for_function("([a]) => S.tracks[a].params.refine_lo_ms === -7", arg=[A])
    assert host.evaluate("([b]) => S.tracks[b].params.refine_lo_ms !== -7", [B]), "no-fan-out: the second file keeps its window"


def test_the_standalone_twin_sets_the_refine_window_of_one_track_with_one_plain_step(plain):
    n0 = plain.evaluate("() => S.undo.length")
    refine(plain, -5)
    plain.wait_for_function("([a]) => S.tracks[a].params.refine_lo_ms === -5", arg=[A])
    assert plain.evaluate("([b]) => S.tracks[b].params.refine_lo_ms !== -5", [B])
    assert top(plain) == ["params", None, n0 + 1]


# ---------------------------------------------------------------- the nudge of a range stays in its clip

def touching():
    """One audio file in two clips that touch in the source (3.0 s) and in the song: the DAW cut it there."""
    return {"gen": 5, "song_end": 6.0, "gone": [], "rows": [{"id": "q1", "name": "Drums", "srcs": [A], "clips": [
        {"src": A, "a": 0.0, "b": 3.0, "s": 0.0, "k": 1.0}, {"src": A, "a": 3.0, "b": 6.0, "s": 3.0, "k": 1.0}]}]}


def range_nudge(page, t0, t1, units):
    page.evaluate("([n, a, b]) => { lnSetSel(n, a, b); }", [A, t0, t1])
    page.evaluate("u => nudgeUnits(u)", units)
    idle(page)


def test_a_range_nudge_stops_at_the_edge_of_its_clip_when_two_clips_of_one_file_touch(host_app, make_project, tmp_path):
    host_open(host_app, build(make_project, tmp_path, "Nudge"))
    take(host_app, touching())
    analyse(host_app)
    take(host_app, touching())
    host_app.evaluate("() => { const x = S.events['Kick In'].find(e => Math.abs(e.t - 2.5) < 0.03); S.nudgeValue = '10ms'; }")
    t_before = host_app.evaluate("() => S.events['Kick In'].filter(e => e.t > 2.4 && e.t < 3.1).map(e => e.t)")
    # a hit 0.5 s before the join, nudged by far more than 0.5 s: 60 x 10 ms
    host_app.evaluate("() => { lnSetSel('Kick In', 2.4, 2.6); nudgeUnits(60); }")
    idle(host_app)
    host_app.wait_for_function("() => !S.events['Kick In'].some(e => Math.abs(e.t - 2.5) < 0.03)")
    inside = host_app.evaluate("() => S.events['Kick In'].filter(e => e.t > 2.4 && e.t < 3.0).map(e => e.t)")
    after = host_app.evaluate("() => S.events['Kick In'].filter(e => e.t >= 3.0 && e.t < 3.5).map(e => e.t)")
    assert len(inside) == 1 and inside[0] > 2.99, ("the hit stops at the end of its clip", inside)
    assert after == [t for t in t_before if t >= 3.0], ("the hit of the second clip did not move and nothing came over", after)
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.fault = ''; HT.rebuild(); HT.paint(); }")


def test_the_standalone_range_nudge_is_not_clamped(plain):
    plain.evaluate("() => { S.nudgeValue = '10ms'; lnSetSel('Kick In', 2.4, 2.6); nudgeUnits(60); }")
    idle(plain)
    plain.wait_for_function("() => !S.events['Kick In'].some(e => Math.abs(e.t - 2.5) < 0.03)")
    moved = plain.evaluate("() => S.events['Kick In'].filter(e => e.t > 2.9).map(e => e.t)")
    assert any(abs(t - 3.1) < 0.02 for t in moved), moved


# ---------------------------------------------------------------- review round 1

def test_a_refused_file_stays_in_the_message_of_the_action(host):
    sid = sid_of(host)
    host.route("**/invoke/track_learn_adopt", lambda route: route.fulfill(status=400, content_type="application/json", body='{"code":400,"message":"planted refusal"}'))
    mark(host, A, 1.0, "Shift+K")
    host.unroute("**/invoke/track_learn_adopt")
    assert near(grey(host, A), 1.0) and not grey(host, B)
    assert not (learn_of(host, sid, B) or {}).get("row")
    text = host.locator("#stMsg").inner_text()
    assert "audio file 2 of 2 of Drums: not applied" in text and "planted refusal" in text, text
    assert host.evaluate("() => _msgLevel") == "error", "the error style"


def test_the_standalone_message_of_a_mark_is_the_old_one(plain):
    mark(plain, A, 1.0, "Shift+K")
    text = plain.locator("#stMsg").inner_text()
    assert "not applied" not in text and "audio file" not in text, text
    assert text.startswith(f"{A}: Forget This"), text
    assert "Forget This on 1 hit" in (plain.locator("#stMsg").get_attribute("title") or text), text   # #823: the number of marked hits is in the tooltip


def test_after_remove_example_on_the_origin_a_hint_shows_and_apply_takes_the_copy_back(host):
    sid = sid_of(host)
    mark(host, A, 1.0, "Shift+K")
    assert near(grey(host, B), 1.0) and host.evaluate("() => document.getElementById('hostLearnNote')") is None
    mid = learn_of(host, sid, A)["marks"][0]["id"]
    host.evaluate("([n, id]) => learnRemove(n, id)", [A, mid])
    idle(host)
    host.wait_for_function("() => document.getElementById('hostLearnNote')")
    assert "holds a copy of an example removed from audio file 1" in host.locator("#hostLearnNote").inner_text()   # #607: the cause in the words of the hint
    host.locator("#hostLearnNote a.hostLearnApply").click()
    idle(host)
    host.wait_for_function("() => !document.getElementById('hostLearnNote')")
    assert not (learn_of(host, sid, B) or {}).get("row"), "the copy of the removed mark is gone"
    assert not grey(host, B), "and file b is no longer filtered by it"


def test_after_a_partial_remove_example_the_hint_shows_and_apply_copies_the_mark_again(host):
    sid = sid_of(host)
    host.evaluate("() => { lnSetSel('Kick In', 0.4, 2.6); }")
    host.keyboard.press("K")
    idle(host)
    m = learn_of(host, sid, A)["marks"][0]
    assert len(m["at"]) >= 3 and learn_of(host, sid, B)["row"][0]["n"] == len(m["at"])
    host.evaluate("([n, id, at]) => B.learnRemove(S.sid, n, id, at).then(r => lnApply(r.track, r.learn, r))", [A, m["id"], m["at"][1]])
    host.evaluate("() => updateStatus()")
    host.wait_for_function("() => document.getElementById('hostLearnNote')")
    host.locator("#hostLearnNote a.hostLearnApply").click()
    idle(host)
    host.wait_for_function("() => !document.getElementById('hostLearnNote')")
    assert learn_of(host, sid, B)["row"][0]["n"] == len(m["at"]) - 1


# ---------------------------------------------------------------- #607: the check before the copy

DUR_B = 9.0
B_ONSETS = [round(0.5 + 0.55 * i, 3) for i in range(14)]   # 14 hits of the bleed kind only: a Forget on bleed in file A takes all of them out


def build_mixed(make_project, tmp_path, tag="Mixed"):
    """File A holds real hits and bleed; file B holds bleed-like hits only (another instrument on the same DAW track)."""
    src = tmp_path / f"src_{tag}"
    src.mkdir()
    on = sorted(REAL + BLEED)
    xa, _ = synth_track(on, DUR, gains_db=[-4.0 if t in REAL else -9.0 for t in on],
                        attacks_ms=[0.5 if t in REAL else 12.0 for t in on], phases=[0.0 if t in REAL else 0.35 for t in on])
    xb, _ = synth_track(B_ONSETS, DUR_B, gains_db=[-9.0] * len(B_ONSETS), attacks_ms=[12.0] * len(B_ONSETS), phases=[0.35] * len(B_ONSETS))
    specs = [(A, write_wav(src / f"{A}.wav", xa), "kick", 36, None), (B, write_wav(src / f"{B}.wav", xb), "kick", 36, None)]
    return make_project.builder.build_project(tmp_path / f"projects_{tag}", tag, specs, "copied")


def mixed_rows():
    return {"gen": 1, "song_end": 20.0, "gone": [], "rows": [{"id": "q1", "name": "Drums", "srcs": [A, B], "clips": [
        {"src": A, "a": 0.0, "b": DUR, "s": 0.0, "k": 1.0}, {"src": B, "a": 0.0, "b": DUR_B, "s": 10.0, "k": 1.0}]}]}


@pytest.fixture
def mixed(host_app, make_project, tmp_path):
    host_open(host_app, build_mixed(make_project, tmp_path))
    take(host_app, mixed_rows())
    analyse(host_app)
    sens150(host_app)
    yield host_app
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.fault = ''; HT.rebuild(); HT.paint(); LN.refused = {}; }")


def learn_then_forget(page):
    mark(page, A, 0.5, "K")
    mark(page, A, 1.0, "Shift+K")


def out_in_service(page, n):
    return len([e for e in invoke(page, "events_get", sid=sid_of(page), name=n)["events"] if e.get("filtered")])


RE_REFUSED = re.compile(r"audio file 2 of 2 of Drums: not applied, the rule would take out (\d+) of (\d+) hits")


def refused_in(text, total):
    m = RE_REFUSED.search(text)
    assert m, text
    assert int(m.group(2)) == total and int(m.group(1)) >= 10, text
    return int(m.group(1))


def test_a_refused_peer_shows_one_line_and_apply_anyway_is_one_undo_step(mixed):
    sid = sid_of(mixed)
    total = len(hits(mixed, B))
    assert total >= 14
    learn_then_forget(mixed)
    assert near(grey(mixed, A), 1.0)
    assert not grey(mixed, B), "the copy is not applied: file B keeps every hit"
    assert out_in_service(mixed, B) == 0
    text = mixed.locator("#stMsg").inner_text()
    out = refused_in(text, total)
    assert mixed.evaluate("() => _msgLevel") == "error"
    note = mixed.locator("#hostLearnNote").inner_text()
    assert refused_in(note, total) == out and "Apply anyway" in note, note
    assert mixed.locator("#hostLearnNote a.hostLearnForce").count() == 1
    n0 = mixed.evaluate("() => S.undo.length")
    mixed.locator("#hostLearnNote a.hostLearnForce").click()
    idle(mixed)
    mixed.wait_for_function("() => !document.getElementById('hostLearnNote')")
    assert len(grey(mixed, B)) == out, "Apply anyway: the rule takes the hits out"
    assert mixed.evaluate("() => S.undo.length") == n0 + 1, "one undo step"
    assert "Dialog" not in mixed.locator("body").inner_text() and mixed.locator("#askModal:visible").count() == 0, "a forced copy does not ask the guard again"
    mixed.evaluate("() => undo()")
    idle(mixed)
    assert not grey(mixed, B), "one undo brings the hits of B back"
    assert not any(e["kind"] == "not" for e in (learn_of(mixed, sid, B) or {}).get("row", []))


def test_a_page_that_sends_no_force_cannot_damage_a_peer(mixed):
    sid = sid_of(mixed)
    learn_then_forget(mixed)
    mid = [m["id"] for m in learn_of(mixed, sid, A)["marks"] if m["kind"] == "not"]
    assert mid
    r = mixed.evaluate("([a, b, ids]) => B.learnAdopt(S.sid, b, a, ids)", [A, B, mid])
    assert r.get("refused") is True and r["adopted"] == 0, r
    assert out_in_service(mixed, B) == 0, "the service stores nothing without force"
    assert not any(e["kind"] == "not" for e in (learn_of(mixed, sid, B) or {}).get("row", []))


def test_a_refused_peer_shows_in_the_does_not_follow_hint_also_after_the_page_forgot_the_refusal(mixed):
    total = len(hits(mixed, B))
    learn_then_forget(mixed)
    refused_in(mixed.locator("#hostLearnNote").inner_text(), total)
    # the page forgets the refusal (a reload): the hint is the plain one, and its Apply asks the service again
    mixed.evaluate("() => { LN.refused = {}; updateStatus(); }")
    note = mixed.locator("#hostLearnNote").inner_text()
    assert "has no copy of the Learn marks of this DAW track yet" in note and "Apply anyway" not in note, note
    mixed.locator("#hostLearnNote a.hostLearnApply").click()
    idle(mixed)
    note = mixed.locator("#hostLearnNote").inner_text()
    refused_in(note, total)
    assert "Apply anyway" in note and not grey(mixed, B), note


def test_the_guard_limit_of_the_page_is_the_one_of_the_answer(mixed):
    got = mixed.evaluate("""() => [
      [0, 10, 40, 41, 400, 3000].map(lnGuardLimit),
      lnGuardCuts({filter: {}, learn_out_before: 0, learn_out_after: 7, hits: 20, hits_before: 20, guard_limit: 5}),
      lnGuardCuts({filter: {}, learn_out_before: 0, learn_out_after: 7, hits: 20, hits_before: 20}),
      lnGuardAdds({hits: 27, hits_before: 20, guard_limit_adds: 5}),
      lnGuardAdds({hits: 27, hits_before: 20})]""")
    assert got[0] == [10, 10, 10, 10.25, 100, 750]
    assert got[1] == 7, "the limit of the answer rules"
    assert got[2] == 0, "an answer without a limit falls back to max(10, 25 %)"
    assert got[3] == 7 and got[4] == 0


def test_the_standalone_twin_has_no_refusal_and_no_force(plain):
    calls = []
    plain.on("request", lambda r: calls.append(r.url.rsplit("/invoke/", 1)[1]) if "/invoke/" in r.url else None)
    mark(plain, A, 1.0, "Shift+K")
    assert "track_learn_adopt" not in calls
    assert plain.evaluate("() => document.getElementById('hostLearnNote')") is None
    assert plain.evaluate("() => [lnRowGaps().length, Object.keys(LN.refused).length]") == [0, 0]
    # the guard of a plain answer still reads its number from the service
    assert plain.evaluate("() => lnGuardCuts({filter: {}, learn_out_before: 0, learn_out_after: 11, hits: 20, hits_before: 20, guard_limit: 10})") == 11


# ---------------------------------------------------------------- #607: Re-analyze Selection and the recipe of the copies

def reanalyze_b(page, extra=""):
    page.evaluate("() => runReanalyzeSelection({ track: 'Kick Sub', t0: 0.0, t1: 4.2 }, false)")
    page.wait_for_function("() => /re-analyzed/.test(document.getElementById('stMsg').textContent)")
    return page.locator("#stMsg").inner_text()


def test_re_analyze_selection_on_a_file_with_copies_says_how_many_new_hits_the_copies_took_out(host):
    mark(host, A, 1.0, "Shift+K")
    assert learn_of(host, sid_of(host), B)["row"]
    text = reanalyze_b(host)
    assert re.search(r"\d+ of \d+ new hits? (is|are) out by the Learn marks of this audio file", text), text
    assert "not judged" not in text, text
    assert near(grey(host, B), 1.0), "the copies judged the new bleed hit of the range"


def test_the_unjudged_line_shows_only_when_the_service_says_so(host):
    mark(host, A, 1.0, "Shift+K")
    host.evaluate("""() => { const f = B.reanalyzeSelection; B.reanalyzeSelection = async (...a) => ({ ...(await f(...a)), unjudged: 2, judged: 0, out: 0 }); }""")
    text = reanalyze_b(host)
    assert "2 new hits in the range were not judged by the copies of this audio file" in text, text


def test_when_hits_are_out_and_unjudged_the_line_shows_both_counts(host):
    mark(host, A, 1.0, "Shift+K")
    host.evaluate("""() => { const f = B.reanalyzeSelection; B.reanalyzeSelection = async (...a) => ({ ...(await f(...a)), unjudged: 2, judged: 5, out: 3 }); }""")
    text = reanalyze_b(host)
    assert "3 of 5 new hits are out by the Learn marks of this audio file and 2 new hits in the range were not judged by the copies of this audio file" in text, text


def test_re_analyze_selection_on_a_file_with_copies_is_one_undo_step_with_the_old_bytes(host):
    sid = sid_of(host)
    mark(host, A, 1.0, "Shift+K")
    before = hits(host, B)
    n0 = host.evaluate("() => S.undo.length")
    reanalyze_b(host)
    assert top(host)[0] == "reanalyze" and top(host)[2] == n0 + 1, "one step"
    host.evaluate("() => undo()")
    host.wait_for_function("(n) => S.undo.length === n", arg=n0)
    host.evaluate("() => flushEvents()")
    assert hits(host, B) == before, "undo gives the hits back, flags included"
    stored = invoke(host, "events_get", sid=sid, name=B)["events"]
    assert [[e["t"], bool(e.get("filtered"))] for e in stored] == before, "and so does the service"


def test_the_standalone_re_analyze_selection_message_is_the_old_one(plain):
    mark(plain, A, 1.0, "Shift+K")
    plain.evaluate("() => runReanalyzeSelection({ track: 'Kick In', t0: 0.0, t1: 4.2 }, false)")
    plain.wait_for_function("() => /re-analyzed/.test(document.getElementById('stMsg').textContent)")
    assert "copies" not in plain.locator("#stMsg").inner_text()


def test_copies_that_the_recipe_cannot_use_show_a_hint(host):
    sid = sid_of(host)
    mark(host, A, 1.0, "Shift+K")
    assert host.evaluate("() => document.getElementById('hostLearnNote')") is None
    assert host.evaluate("n => lnRowUnused(n)", B) == 0
    host.evaluate("n => { S.tracks[n].learn = { ...S.tracks[n].learn, method: 'mfcc-2' }; updateStatus(); }", B)
    assert host.evaluate("n => lnRowUnused(n)", B) > 0
    note = host.locator("#hostLearnNote").inner_text()
    assert "audio file 2 of 2 of Drums holds copies that its recipe cannot use" in note, note
    assert host.locator("#hostLearnNote a").count() == 0, "no button: Apply would copy nothing new"


def test_the_standalone_page_never_shows_the_copies_hint(plain):
    mark(plain, A, 1.0, "Shift+K")
    plain.evaluate("n => { S.tracks[n].learn = { ...S.tracks[n].learn, method: 'mfcc-2', row: [{ id: 'm9', from: 'x', kind: 'not', fps: [[0]], atk: [0], at: [0] }] }; updateStatus(); }", A)
    assert plain.evaluate("() => lnRowUnused('Kick In')") == 0
    assert plain.evaluate("() => document.getElementById('hostLearnNote')") is None


# ---------------------------------------------------------------- #607 fix round 1: one question, merged refusals, reset, unchecked

A_REAL = [round(0.5 + 1.0 * i, 3) for i in range(12)]
A_BLEED = [round(1.0 + 1.0 * i, 3) for i in range(14)]
DUR_A = 16.0


def build_big(make_project, tmp_path, tag="Big"):
    """File A holds 12 real hits and 14 bleed hits (a Forget on bleed takes out more than the guard allows on A itself); file B holds bleed-like hits only."""
    src = tmp_path / f"src_{tag}"
    src.mkdir()
    on = sorted(A_REAL + A_BLEED)
    xa, _ = synth_track(on, DUR_A, gains_db=[-4.0 if t in A_REAL else -9.0 for t in on],
                        attacks_ms=[0.5 if t in A_REAL else 12.0 for t in on], phases=[0.0 if t in A_REAL else 0.35 for t in on])
    xb, _ = synth_track(B_ONSETS, DUR_B, gains_db=[-9.0] * len(B_ONSETS), attacks_ms=[12.0] * len(B_ONSETS), phases=[0.35] * len(B_ONSETS))
    specs = [(A, write_wav(src / f"{A}.wav", xa), "kick", 36, None), (B, write_wav(src / f"{B}.wav", xb), "kick", 36, None)]
    return make_project.builder.build_project(tmp_path / f"projects_{tag}", tag, specs, "copied")


def big_rows():
    return {"gen": 1, "song_end": 30.0, "gone": [], "rows": [{"id": "q1", "name": "Drums", "srcs": [A, B], "clips": [
        {"src": A, "a": 0.0, "b": DUR_A, "s": 0.0, "k": 1.0}, {"src": B, "a": 0.0, "b": DUR_B, "s": 20.0, "k": 1.0}]}]}


@pytest.fixture
def big(host_app, make_project, tmp_path):
    host_open(host_app, build_big(make_project, tmp_path))
    take(host_app, big_rows())
    analyse(host_app)
    sens150(host_app)
    yield host_app
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.fault = ''; HT.rebuild(); HT.paint(); LN.refused = {}; }")


def dialog(page):
    page.wait_for_selector("#confirmModal:not(.hidden)")
    return page.locator("#confirmMsg").inner_text(), [b.inner_text() for b in page.locator("#confirmActions button").all()]


def click_dialog(page, label):
    page.locator("#confirmActions button", has_text=label).click()
    page.wait_for_selector("#confirmModal.hidden", state="attached")


def test_one_dialog_for_the_own_file_and_the_refused_file_and_keep_on_all_is_one_undo_step(big):
    mark(big, A, 0.5, "K")
    before = {n: hits(big, n) for n in (A, B)}
    assert not grey(big, B)
    n0 = big.evaluate("() => S.undo.length")
    mark(big, A, 1.0, "Shift+K")
    msg, buttons = dialog(big)
    assert buttons == ["Keep on all audio files", "Keep on this audio file only", "Undo"], buttons
    assert "audio file 1 of 2 of Drums: Learn takes" in msg and "audio file 2 of 2 of Drums: would take out" in msg, msg
    assert len(grey(big, A)) >= 11 and not grey(big, B), "the refused file is untouched while the question is open"
    assert big.evaluate("() => S.undo.length") == n0 + 1
    click_dialog(big, "Keep on all audio files")
    big.wait_for_function("() => document.querySelectorAll('#confirmModal:not(.hidden)').length === 0")
    idle(big)
    big.wait_for_function("(n) => S.events[n].some(e => e.filtered)", arg=B)
    assert big.evaluate("() => S.undo.length") == n0 + 1, "ONE undo step for the whole action"
    assert top(big)[1] == [A, B] and top(big)[0] == "group", top(big)
    assert big.evaluate("() => document.getElementById('hostLearnNote')") is None
    big.evaluate("() => undo()")
    big.wait_for_function("(n) => S.undo.length === n", arg=n0)
    idle(big)
    assert {n: hits(big, n) for n in (A, B)} == before, "one undo restores both files"


def test_keep_on_this_audio_file_only_leaves_the_refused_file_and_the_line(big):
    mark(big, A, 0.5, "K")
    mark(big, A, 1.0, "Shift+K")
    dialog(big)
    click_dialog(big, "Keep on this audio file only")
    idle(big)
    assert len(grey(big, A)) >= 11 and not grey(big, B)
    note = big.locator("#hostLearnNote").inner_text()
    assert "not applied, the rule would take out" in note and "Apply anyway" in note, note


def test_when_only_the_peer_is_over_the_limit_there_is_no_dialog_only_the_line(mixed):
    learn_then_forget(mixed)
    assert mixed.locator("#confirmModal:not(.hidden)").count() == 0
    assert "Apply anyway" in mixed.locator("#hostLearnNote").inner_text()


def test_the_standalone_guard_dialog_has_its_two_buttons(plain):
    plain.evaluate("() => { lnGuard({ filter: {}, track: 'Kick In', learn_out_before: 0, learn_out_after: 30, hits: 40, hits_before: 40 }); }")
    msg, buttons = dialog(plain)
    assert buttons == ["Keep", "Undo"], buttons
    assert msg.startswith("Learn now takes 30 of 40 hits out"), msg
    click_dialog(plain, "Keep")


def test_two_refused_marks_make_one_line_and_the_button_applies_what_the_line_says(big):
    mark(big, A, 0.5, "K")
    mark(big, A, 1.0, "Shift+K")
    dialog(big)
    click_dialog(big, "Keep on this audio file only")
    idle(big)
    first = int(re.search(r"take out (\d+) of", big.locator("#hostLearnNote").inner_text()).group(1))
    mark(big, A, 2.0, "Shift+K")
    if big.locator("#confirmModal:not(.hidden)").count():
        click_dialog(big, "Keep on this audio file only")
        idle(big)
    note = big.locator("#hostLearnNote").inner_text()
    both = int(re.search(r"take out (\d+) of", note).group(1))
    assert both >= first, note
    sid = sid_of(big)
    not_ids = sorted(m["id"] for m in learn_of(big, sid, A)["marks"] if m["kind"] == "not")
    assert len(not_ids) >= 2
    assert sorted(big.evaluate("() => Object.values(LN.refused).flatMap(x => x.ids)")) == not_ids, "the entry holds the ids of both refused marks"
    big.locator("#hostLearnNote a.hostLearnForce").click()
    idle(big)
    big.wait_for_function("(n) => S.events[n].some(e => e.filtered)", arg=B)
    assert len(grey(big, B)) == both, "one click applies what the line said"
    assert sorted(e["id"] for e in learn_of(big, sid, B)["row"] if e["kind"] == "not") == not_ids


def test_a_refusal_does_not_survive_the_load_of_another_project(host_app, make_project, tmp_path):
    host_open(host_app, build_mixed(make_project, tmp_path, "One"))
    take(host_app, mixed_rows())
    analyse(host_app)
    sens150(host_app)
    learn_then_forget(host_app)
    assert host_app.evaluate("() => Object.keys(LN.refused).length") == 1
    # the reset of a load (session.js calls lnReset) empties the memory by itself, before any status paint can
    host_app.evaluate("() => { LN.refused = { 'Kick Sub|Kick In': { ids: ['m2'], text: 'x' } }; lnReset(); }")
    assert host_app.evaluate("() => Object.keys(LN.refused).length") == 0
    host_open(host_app, build_mixed(make_project, tmp_path, "Two"))   # the same track names
    take(host_app, mixed_rows())
    analyse(host_app)
    sens150(host_app)
    assert host_app.evaluate("() => Object.keys(LN.refused).length") == 0, "the refusal of the first project is gone"
    # the same marks (the same ids) made without the copy: the hint is the plain one, not the old refusal
    host_app.evaluate("() => { HT.fault = 'no-fan-out'; }")
    learn_then_forget(host_app)
    host_app.evaluate("() => { HT.fault = ''; updateStatus(); }")
    note = host_app.locator("#hostLearnNote").inner_text()
    assert "has no copy of the Learn marks of this DAW track yet" in note and "would take out" not in note, note
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.fault = ''; HT.rebuild(); HT.paint(); LN.refused = {}; }")


def test_a_peer_that_cannot_be_checked_shows_that_in_the_line(host):
    body = '{"adopted":0,"refused":true,"unchecked":true,"reason":"no kept detection: re-analyze it once","from":"Kick In","learn":null,"track":"Kick Sub","routed":false}'
    host.route("**/invoke/track_learn_adopt", lambda route: route.fulfill(status=200, content_type="application/json", body=body))
    mark(host, A, 1.0, "Shift+K")
    host.unroute("**/invoke/track_learn_adopt")
    text = host.locator("#stMsg").inner_text()
    want = "audio file 2 of 2 of Drums: not applied, the audio file could not be checked (no kept detection: re-analyze it once)"
    assert want in text, text
    assert want in host.locator("#hostLearnNote").inner_text()
    host.evaluate("() => { LN.refused = {}; }")


# ---------------------------------------------------------------- #607 fix round 2

def test_a_second_ask_that_stores_the_copy_is_a_step_of_the_action_and_the_file_is_not_listed(big):
    """Mark 1 is refused on file B (kept on A only). Mark 2 asks again with both marks; the TEST DRIVER turns that second ask into a call with
    force (the request body is rewritten, the answer is the real answer of the service), so the service stores the copy. A real fixture where
    the union fits and each mark alone does not cannot be made with this kit."""
    import json
    sid = sid_of(big)
    mark(big, A, 0.5, "K")
    mark(big, A, 1.0, "Shift+K")
    dialog(big)
    click_dialog(big, "Keep on this audio file only")
    idle(big)
    assert big.evaluate("() => Object.keys(LN.refused).length") == 1
    before = (hits(big, B), learn_of(big, sid, B))
    asked = []

    def rewrite(route):
        body = route.request.post_data_json
        forced = len(body.get("ids", [])) == 2 and not body.get("force")
        asked.append({"ids": body.get("ids"), "rewritten": forced})
        if forced:
            body["force"] = True
            route.continue_(post_data=json.dumps(body))
        else:
            route.continue_()

    big.route("**/invoke/track_learn_adopt", rewrite)
    n0 = big.evaluate("() => S.undo.length")
    mark(big, A, 2.0, "Shift+K")
    big.wait_for_function("(n) => S.events[n].some(e => e.filtered)", arg=B)
    if big.locator("#confirmModal:not(.hidden)").count():   # the own file may ask on its own
        assert "audio file 2 of 2" not in big.locator("#confirmMsg").inner_text(), "the stored file is not listed as refused"
        click_dialog(big, "Keep")
    big.unroute("**/invoke/track_learn_adopt")
    assert len([a for a in asked if a["rewritten"]]) == 1 and len(asked) == 2, asked
    text = big.locator("#stMsg").get_attribute("title")
    assert "audio file 2:" in text and "not applied" not in text, text
    assert big.evaluate("() => Object.keys(LN.refused).length") == 0 and big.evaluate("() => document.getElementById('hostLearnNote')") is None
    assert big.evaluate("() => S.undo.length") == n0 + 1, "ONE undo entry for the action, no hidden push"
    assert top(big)[0] == "group" and top(big)[1] == [A, B], top(big)
    assert len(grey(big, B)) > 0
    big.evaluate("() => undo()")
    big.wait_for_function("(n) => S.undo.length === n", arg=n0)
    idle(big)
    assert (hits(big, B), learn_of(big, sid, B)) == before, "one undo restores the peer to its state before the action"


def test_the_default_button_of_the_dialog_with_refused_files_is_undo_as_in_the_dialog_of_one_file(big):
    mark(big, A, 0.5, "K")
    mark(big, A, 1.0, "Shift+K")
    _, buttons = dialog(big)
    assert buttons[0] == "Keep on all audio files"
    assert big.locator("#confirmActions button.primary").all_inner_texts() == ["Undo"]
    click_dialog(big, "Keep on this audio file only")


def test_the_default_button_of_the_standalone_dialog_is_undo(plain):
    plain.evaluate("() => { lnGuard({ filter: {}, track: 'Kick In', learn_out_before: 0, learn_out_after: 30, hits: 40, hits_before: 40 }); }")
    dialog(plain)
    assert plain.locator("#confirmActions button.primary").all_inner_texts() == ["Undo"]
    click_dialog(plain, "Keep")


def test_a_refusal_is_not_asked_again_with_the_ids_it_just_carried(big):
    got = big.evaluate("""async () => {
      const calls = [], orig = B.learnAdopt;
      B.learnAdopt = async (...a) => { calls.push(a[3]); return { refused: true, would_out: 20, would_add: 0, would_hits: 28, hits_before: 28 }; };
      try {
        LN.refused = { 'Kick Sub|Kick In': { ids: ['m2'], text: 'x' } };
        await lnRefuse('Kick Sub', 'Kick In', ['m2', 'm3'], { refused: true, would_out: 10, would_hits: 28 });   // this call carried every id
        const same = calls.length;
        await lnRefuse('Kick Sub', 'Kick In', ['m4'], { refused: true, would_out: 10, would_hits: 28 });        // a new mark: one ask with the union
        return [same, calls.length, calls[0], LN.refused['Kick Sub|Kick In'].text];
      } finally { B.learnAdopt = orig; LN.refused = {}; }
    }""")
    assert got[0] == 0, "no second ask with the ids that just refused"
    assert got[1] == 1 and sorted(got[2]) == ["m2", "m3", "m4"], got
    assert "take out 20 of 28 hits" in got[3], "the line uses the answer of the last call"


def test_apply_asks_the_service_once_for_a_file(big):
    mark(big, A, 0.5, "K")
    mark(big, A, 1.0, "Shift+K")
    dialog(big)
    click_dialog(big, "Keep on this audio file only")
    idle(big)
    big.evaluate("() => { LN.refused = {}; updateStatus(); }")   # the page forgot the refusal (a reload): the plain Apply
    calls = []
    big.on("request", lambda r: calls.append(r.url) if r.url.endswith("/invoke/track_learn_adopt") else None)
    big.locator("#hostLearnNote a.hostLearnApply").click()
    idle(big)
    assert len(calls) == 1, calls
    assert "Apply anyway" in big.locator("#hostLearnNote").inner_text()


# ---------------------------------------------------------------- #610: the copies are light on the wire

def test_the_page_holds_no_vectors_and_one_undo_restores_the_copies(host):
    sid = sid_of(host)
    mark(host, A, 1.0, "Shift+K")
    e = host.evaluate("n => S.tracks[n].learn.row[0]", B)
    assert "fps" not in e and "atk" not in e and e["n"] >= 1 and len(e["ref"]) == 32, e
    assert host.evaluate("() => JSON.stringify(S.undo[S.undo.length - 1]).length") < 10000, "an undo step holds no vectors"
    grey_before = grey(host, B)
    host.evaluate("() => undo()")
    host.wait_for_function("() => S.undo.length === 0 || S.redo.length === 1")
    idle(host)
    assert not (learn_of(host, sid, B) or {}).get("row")
    host.evaluate("() => redo()")
    host.wait_for_function("() => S.redo.length === 0")
    idle(host)
    assert learn_of(host, sid, B)["row"][0]["n"] == e["n"], "redo got the stored vectors back"
    assert grey(host, B) == grey_before


def test_the_copies_count_and_the_recipe_hint_read_the_light_entry(host):
    mark(host, A, 1.0, "Shift+K")
    n = host.evaluate("n => S.tracks[n].learn.row[0].n", B)
    assert host.evaluate("n => lnRowCopies(n)", B) == n >= 1
    assert host.evaluate("n => lnRowUnused(n)", B) == 0
    host.evaluate("n => { S.tracks[n].learn = { ...S.tracks[n].learn, method: 'mfcc-2' }; }", B)
    assert host.evaluate("n => lnRowUnused(n)", B) == n


def test_an_undo_after_the_service_forgot_the_copies_says_so_and_keeps_the_step(host):
    sid = sid_of(host)
    mark(host, A, 1.0, "Shift+K")
    mark(host, A, 2.0, "Shift+K")
    before = learn_of(host, sid, B)
    n = host.evaluate("() => S.undo.length")
    # the first undo needs the copies of the first mark: its light entry names a store entry the service does not hold
    host.evaluate("""() => { const st = S.undo[S.undo.length - 1].steps.find(x => x.track === 'Kick Sub'); st.before.row.forEach(x => { x.ref = '0'.repeat(32); }); }""")
    host.evaluate("() => undo()")
    host.wait_for_function("() => /Undo is not possible/.test(document.getElementById('stMsg').textContent)")
    idle(host)
    assert "the Learn data is no longer in memory" in host.locator("#stMsg").inner_text()
    assert host.evaluate("() => [S.undo.length, S.redo.length]") == [n, 0], "the step stays on its stack"
    assert learn_of(host, sid, B) == before, "nothing was stored"


def test_the_standalone_twin_has_no_light_entry(plain):
    mark(plain, A, 1.0, "Shift+K")
    assert "ref" not in plain.evaluate("n => JSON.stringify(S.tracks[n].learn)", A)
    assert plain.evaluate("() => lnLight(S.tracks['Kick In'].learn)") is False
    assert plain.evaluate("() => lnApplyOp(S.undo[S.undo.length - 1], true) === undefined") is True, "a plain step answers nothing, as before"


# ---------------------------------------------------------------- #623: the row re-pick tries again when the project store is busy

def stub_peer_store(page, answers):
    """The store of the peer audio file B answers 409 "another write of the project is in progress" `answers` times, then the
    service answers. A switch in the page (B.repick), no timing: the same answer the project store guard gives to the later of
    two stores. window.__calls lists every re-pick the page sends as [track, store]."""
    page.evaluate("""([b, n]) => { window.__calls = []; window.__busy = n; window.__orig = B.repick;
      B.repick = (sid, name, params, store) => { window.__calls.push([name, !!store]);
        if (store && name === b && window.__busy > 0) { window.__busy--;
          const e = new Error('409: another write of the project is in progress: try again'); e.status = 409; return Promise.reject(e); }
        return window.__orig(sid, name, params, store); }; }""", [B, answers])


def unstub_peer_store(page):
    page.evaluate("() => { if (window.__orig) B.repick = window.__orig; window.__orig = null; }")


def sens_to(page, v):
    inspect_track(page, A)
    page.locator("#insParams .pSens").fill(str(v))   # fill sends input and ONE change: one store of A
    page.wait_for_function("() => !hgRepickBusy()")
    page.evaluate("() => { if (document.activeElement && document.activeElement.blur) document.activeElement.blur(); }")


def stored_hits(page, n):
    return len(invoke(page, "events_get", sid=sid_of(page), name=n)["events"])


def test_a_peer_store_that_meets_another_write_is_tried_again_and_the_action_is_one_undo_step(host):
    n_before, undo_before = len(hits(host, B)), host.evaluate("() => S.undo.length")
    stub_peer_store(host, 1)
    try:
        sens_to(host, 40)
        calls = host.evaluate("() => window.__calls")
    finally:
        unstub_peer_store(host)
    assert len(hits(host, A)) != n_before, "the fixture: the new sensitivity changes the hits of A"
    assert len(hits(host, B)) == len(hits(host, A)), "B holds the re-picked hits"
    assert [c for c in calls if c == [B, True]].count([B, True]) >= 2, f"the page tried the store of B again: {calls}"
    assert stored_hits(host, B) == len(hits(host, B)) == stored_hits(host, A), "the service stores the same hits"
    assert host.evaluate("() => S.undo.length") == undo_before + 1
    assert top(host)[0] == "group" and set(top(host)[1]) == {A, B}
    host.evaluate("() => undo()")
    idle(host)
    assert len(hits(host, A)) == n_before == len(hits(host, B)), "one undo brings both files back"


def test_a_peer_store_that_stays_busy_names_the_audio_file_and_stores_nothing_half(host):
    n_before, undo_before = len(hits(host, B)), host.evaluate("() => S.undo.length")
    stub_peer_store(host, 99)
    try:
        sens_to(host, 40)
        calls = host.evaluate("() => window.__calls")
        msg = host.locator("#stMsg").inner_text()
    finally:
        unstub_peer_store(host)
    assert 2 <= [c for c in calls if c == [B, True]].count([B, True]) <= 6, f"a bounded number of tries: {calls}"
    assert "re-pick of audio file 2 of 2 of Drums" in msg and "another write of the project" in msg, msg
    assert len(hits(host, B)) == n_before == stored_hits(host, B), "B keeps its old hits, in the page and in the service"
    assert host.evaluate("() => S.undo.length") == undo_before + 1 and host.evaluate("() => [S.undo[S.undo.length - 1].type, S.undo[S.undo.length - 1].track]") == ["repick", A], "the one undo step is the re-pick of the file that was stored"
    host.evaluate("() => undo()")
    idle(host)
    assert len(hits(host, A)) == n_before == len(hits(host, B))


def test_the_standalone_twin_makes_no_new_call_and_never_retries(plain):
    stub_peer_store(plain, 0)   # only the call list: a 409 is never sent
    try:
        sens_to(plain, 40)
        calls = plain.evaluate("() => window.__calls")
    finally:
        unstub_peer_store(plain)
    assert calls and {c[0] for c in calls} == {A}, f"the standalone sensitivity reaches one track only: {calls}"
    stores = [c for c in calls if c[1]]
    assert len(stores) == 1, f"one store, no second store and no retry: {calls}"
