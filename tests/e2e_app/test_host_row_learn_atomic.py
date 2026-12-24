"""#900: K, Shift+K and "Keep on all audio files" on a DAW row change all files or none.

The page makes one track_learn_adopt call per other audio file of the row. The tests plant a service failure of one of them. A file that the
Learn guard refuses (#607, "Apply anyway") is a decision and stays as it was."""
import pytest

from helpers import synth_track, write_wav
from test_host_learn_row import (A, A_BLEED, A_REAL, B, B_ONSETS, DUR_A, DUR_B, analyse, click_dialog, dialog, grey,  # noqa: F401
                                 host, host_open, idle, mark, sens150, sid_of, take, top)
from test_host_row_atomic import SAID, edit_by_hand, idle as written, refused_changes_nothing, stored

C = "Kick Out"


def k_add(page):
    """K on a range with no hit: the hit is added and learned."""
    page.evaluate("""n => { lnSetSel(null); S.sel = null; const e = S.events[n].find(e => Math.abs(e.t - 1.5) < 0.03);
      if (e) window.__gone = e.id; }""", A)
    page.evaluate("n => { lnSetSel(n, 1.45, 1.55); drawInfo(); }", A)
    page.keyboard.press("K")
    idle(page)


@pytest.mark.parametrize("what", ["K", "Shift+K", "K adds a hit"])
def test_a_failed_file_leaves_no_file_of_the_row_with_the_mark(host, what):
    sid = sid_of(host)
    edit_by_hand(host)
    if what == "K adds a hit":
        host.evaluate("""n => edCall(n, evs => ({ ops: [{ op: 'delete', index: evs.findIndex(e => Math.abs(e.t - 1.5) < 0.03) }] }))""", A)
        written(host)
        act = k_add
    else:
        act = lambda p: mark(p, A, 1.0, what)
    before, undo0 = refused_changes_nothing(host, sid, "learnAdopt", act)
    act(host)                                                       # without the failure: both files, one step
    written(host)
    assert all(stored(host, sid)[n]["learn"] != before[n]["learn"] for n in (A, B))
    assert host.evaluate("() => S.undo.length") == undo0[0] + 1


def build_three(make_project, tmp_path):
    """File A holds real hits and bleed (a Forget on bleed takes out more than the guard allows); B and C hold bleed-like hits only."""
    src = tmp_path / "src_three"
    src.mkdir()
    on = sorted(A_REAL + A_BLEED)
    xa, _ = synth_track(on, DUR_A, gains_db=[-4.0 if t in A_REAL else -9.0 for t in on],
                        attacks_ms=[0.5 if t in A_REAL else 12.0 for t in on], phases=[0.0 if t in A_REAL else 0.35 for t in on])
    xb, _ = synth_track(B_ONSETS, DUR_B, gains_db=[-9.0] * len(B_ONSETS), attacks_ms=[12.0] * len(B_ONSETS), phases=[0.35] * len(B_ONSETS))
    specs = [(A, write_wav(src / f"{A}.wav", xa), "kick", 36, None), (B, write_wav(src / f"{B}.wav", xb), "kick", 36, None),
             (C, write_wav(src / f"{C}.wav", xb), "kick", 36, None)]
    return make_project.builder.build_project(tmp_path / "projects_three", "Three", specs, "copied")


@pytest.fixture
def three(host_app, make_project, tmp_path):
    host_open(host_app, build_three(make_project, tmp_path))
    clip = lambda n, d, s: {"src": n, "a": 0.0, "b": d, "s": s, "k": 1.0}
    take(host_app, {"gen": 1, "song_end": 45.0, "gone": [], "rows": [{"id": "q1", "name": "Drums", "srcs": [A, B, C],
                    "clips": [clip(A, DUR_A, 0.0), clip(B, DUR_B, 20.0), clip(C, DUR_B, 32.0)]}]})
    analyse(host_app)
    sens150(host_app)
    yield host_app
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.fault = ''; HT.rebuild(); HT.paint(); LN.refused = {}; }")


def all_stored(page, sid):
    from app_support import invoke
    tracks = invoke(page, "tracks_get", sid=sid)["tracks"]
    return {n: (invoke(page, "events_get", sid=sid, name=n)["events"], tracks[n].get("learn")) for n in (A, B, C)}


def open_dialog(page):
    mark(page, A, 0.5, "K")
    mark(page, A, 1.0, "Shift+K")
    msg, buttons = dialog(page)
    assert "audio file 2 of 3 of Drums: would take out" in msg and "audio file 3 of 3 of Drums: would take out" in msg, msg


@pytest.mark.parametrize("bad,place", [(B, 2), (C, 3)])
def test_keep_on_all_audio_files_takes_every_file_or_none(three, bad, place):
    sid = sid_of(three)
    open_dialog(three)
    before, seen, n0 = all_stored(three, sid), {n: grey(three, n) for n in (A, B, C)}, three.evaluate("() => S.undo.length")
    three.evaluate("""bad => { const real = B.learnAdopt; window.__lift = () => { B.learnAdopt = real; };
      B.learnAdopt = (sid, to, from, ids, force) => force && to === bad ? Promise.reject(new Error("409: planted failure")) : real(sid, to, from, ids, force); }""", bad)
    click_dialog(three, "Keep on all audio files")
    written(three)
    assert all_stored(three, sid) == before                          # no file has the rule of this click
    assert {n: grey(three, n) for n in (A, B, C)} == seen
    assert three.evaluate("() => S.undo.length") == n0
    assert three.evaluate("() => document.getElementById('stMsg').textContent") == f"Nothing changed: audio file {place} of 3 of Drums refused the change."
    three.evaluate("() => window.__lift()")
    note = three.locator("#hostLearnNote")                           # #607: the refused files stay offered
    assert "Apply anyway" in note.inner_text()
    note.locator("a.hostLearnForce").click()
    written(three)
    assert grey(three, B) and grey(three, C)
    assert three.evaluate("() => S.undo.length") == n0 + 1


def test_keep_on_all_audio_files_is_one_undo_step_for_three_files(three):
    open_dialog(three)
    n0 = three.evaluate("() => S.undo.length")
    click_dialog(three, "Keep on all audio files")
    written(three)
    assert grey(three, B) and grey(three, C)
    assert three.evaluate("() => S.undo.length") == n0 and top(three)[1] == [A, B, C], top(three)
