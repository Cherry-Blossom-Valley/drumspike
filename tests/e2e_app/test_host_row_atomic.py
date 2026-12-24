"""#899: an action on a DAW row with several audio files changes all files or none.

The page makes one service call per audio file of the row. The tests plant a refusal of the calls for the second file (Kick Sub), as a
service that refuses them does. Each file holds a hand velocity and a confirmed hit: a refused action leaves both."""
import pytest

from app_support import inspect_track, invoke, wait_until
from test_host_learn_row import A, B, analyse, build, host, host_open, mark, rows, sens150, sid_of, take  # noqa: F401

PARAM_DEFAULTS = {"refine_lo_ms": -2}   # the shown default: an undo writes it
SAID = "Nothing changed: audio file 2 of 2 of Drums refused the change."
PART = "Only a part changed: audio file 1 of 2 of Drums. Use Undo to take it back."

PLANT = """([fn, rules]) => {
  const real = B[fn], calls = {};
  window.__refusals = 0;
  window.__lift = () => { B[fn] = real; };
  B[fn] = (sid, track, ...rest) => {
    calls[track] = (calls[track] || 0) + 1;
    if (track in rules && calls[track] >= rules[track] && !(fn === "repick" && !rest[1])) { window.__refusals++; return Promise.reject(new Error("409: planted refusal")); }
    return real(sid, track, ...rest);
  };
}"""


def plant(page, fn, rules=None):
    page.evaluate(PLANT, [fn, rules or {B: 1}])


def idle(page):
    page.wait_for_function("() => !hgRepickBusy() && !SH.pending && !LN.pending")
    page.evaluate("async () => { await flushEvents(); await Promise.all(Object.values(HG.queue || {})); await edIdle(); }")


def edit_by_hand(page):
    """A hand velocity and a confirmed hit on each file."""
    for n in (A, B):
        page.evaluate("n => edCall(n, () => ({ ops: [{ op: 'velocity', index: 0, v: 33, edited: true }, { op: 'review', index: 1, reviewed: true }] }))", n)
    idle(page)


def stored(page, sid):
    tracks = invoke(page, "tracks_get", sid=sid)["tracks"]
    return {n: {"events": invoke(page, "events_get", sid=sid, name=n)["events"], "params": tracks[n].get("params"),
                "learn": tracks[n].get("learn")} for n in (A, B)}


def shown(page):
    return page.evaluate("""ns => ns.map(n => [S.events[n].map(e => [e.t, e.v, !!e.cut, !!e.filtered, !!e.edited, !!e.reviewed]),
      ['sensitivity', 'thresholds', 'vel_lo_db', 'vel_hi_db', 'vel_cut_db', 'shift_samples', 'refine_lo_ms'].map(k => (S.tracks[n].params || {})[k] ?? null)])""", [A, B])


def field(page, cls, value):
    inspect_track(page, A)
    page.evaluate("([c, v]) => { const f = document.querySelector('#insParams ' + c); f.value = v; f.dispatchEvent(new Event('input')); f.dispatchEvent(new Event('change')); }", [cls, value])


ACTIONS = {
    "repick": ("repick", lambda p: field(p, ".pSens", "60")),
    "loudness": ("velocitySet", lambda p: field(p, ".pVLo", "-20")),
    "refine": ("paramsSet", lambda p: field(p, ".pRefineLo", "-5")),
    "shift": ("shiftSet", lambda p: field(p, ".pShift", "10")),
}


def refused_changes_nothing(page, sid, fn, act):
    before, seen, undo0 = stored(page, sid), shown(page), page.evaluate("() => [S.undo.length, S.redo.length]")
    plant(page, fn)
    act(page)
    page.wait_for_function("() => window.__refusals > 0")
    idle(page)
    assert stored(page, sid) == before                              # hits, hand edits, confirmations, parameters, Learn
    assert shown(page) == seen
    assert page.evaluate("() => [S.undo.length, S.redo.length]") == undo0
    assert page.evaluate("() => document.getElementById('stMsg').textContent") == SAID
    wait_until(lambda: page.evaluate("() => !hgRepickBusy()"), msg="not busy")
    page.evaluate("() => window.__lift()")
    return before, undo0


@pytest.mark.parametrize("what", list(ACTIONS))
def test_a_refused_file_leaves_every_file_of_the_row_as_it_was(host, what):
    sid = sid_of(host)
    fn, act = ACTIONS[what]
    edit_by_hand(host)
    before, undo0 = refused_changes_nothing(host, sid, fn, act)
    act(host)                                                       # the same action without a refusal: both files, one step
    idle(host)
    wait_until(lambda: all(stored(host, sid)[n] != before[n] for n in (A, B)), msg="both files changed")
    assert host.evaluate("() => S.undo.length") == undo0[0] + 1


def test_a_refused_hit_write_of_a_loudness_range_takes_the_row_back(host):
    sid = sid_of(host)
    edit_by_hand(host)
    refused_changes_nothing(host, sid, "setEvents", ACTIONS["loudness"][1])
    assert host.evaluate("() => document.getElementById('stEvFail').classList.contains('hidden') && !pendingWriteTracks().length")


def test_a_row_re_pick_shows_every_file_when_the_inspector_leaves_the_track_meanwhile(host):
    sid = sid_of(host)
    before, n0 = stored(host, sid), host.evaluate("() => S.undo.length")
    host.evaluate("""b => { const real = B.repick;
      B.repick = async (sid, track, p, store) => { const r = await real(sid, track, p, store); if (store && track === b) { HG.name = null; B.repick = real; } return r; }; }""", B)
    ACTIONS["repick"][1](host)
    host.wait_for_function("n => S.undo.length === n + 1", arg=n0)
    idle(host)
    after = stored(host, sid)
    for n in (A, B):
        assert after[n] != before[n]
        assert host.evaluate("n => S.events[n].map(e => e.t)", n) == [e["t"] for e in after[n]["events"]]
    assert host.evaluate("() => S.undo.at(-1).steps.map(s => [s.type, s.track])") == [["repick", A], ["repick", B]]


OWN = {A: {"vel_lo_db": -40, "vel_hi_db": -6, "vel_cut_db": -30, "refine_lo_ms": -3, "refine_hi_ms": 9, "min_gap_ms": 25, "shift": 5},
       B: {"vel_lo_db": -33, "vel_hi_db": -3, "vel_cut_db": -36, "refine_lo_ms": -7, "refine_hi_ms": 15, "min_gap_ms": 35, "shift": 48}}


def own_settings(page):
    """Each file of the row with its own shift, loudness range, cut, refine window and minimum gap."""
    for n, own in OWN.items():
        page.evaluate("""async ([n, o]) => { const { shift, ...rest } = o, t = S.tracks[n];
          Object.assign(t.params, rest); await B.paramsSet(S.sid, n, t.params); await shiftApply(n, shift); syncInspector(true); }""", [n, own])
    idle(page)


def settings(page, sid):
    """The stored parameters without the two that a re-pick sets."""
    return {n: {k: v for k, v in f["params"].items() if k not in ("sensitivity", "thresholds")} for n, f in stored(page, sid).items()}


def step(page, fn):
    page.evaluate("f => { window[f](); }", fn)
    idle(page)


def test_a_row_re_pick_keeps_the_own_settings_of_every_file(host):
    sid = sid_of(host)
    own_settings(host)
    want, before = settings(host, sid), stored(host, sid)
    assert want[A] != want[B] and want[B]["shift_samples"] == 48
    ACTIONS["repick"][1](host)
    idle(host)
    after = stored(host, sid)
    assert all(after[n]["params"]["sensitivity"] == 60 for n in (A, B))
    assert settings(host, sid) == want
    unshifted = host.evaluate("async n => (await B.repick(S.sid, n, { ...S.tracks[n].params, shift_samples: 0 }, false)).events.map(e => e.t)", B)
    sr = host.evaluate("n => S.tracks[n].sr", B)
    assert [round(e["t"] * sr) for e in after[B]["events"]] == [round(t * sr) + 48 for t in unshifted], "the hits of file 2 carry its shift"
    for fn, sens in (("undo", before[B]["params"].get("sensitivity")), ("redo", 60)):
        step(host, fn)
        wait_until(lambda: [stored(host, sid)[n]["params"].get("sensitivity") for n in (A, B)][1] == sens, msg=fn)
        assert settings(host, sid) == want, fn


SLOW = """() => {
  window.__busy = false; window.__collided = [];
  for (const fn of ['setEvents', 'paramsSet', 'velocitySet']) {
    const real = B[fn];
    B[fn] = async (...a) => {   // one writer at a time, as the service, and a write that takes its time
      if (window.__busy) { window.__collided.push(fn); throw new Error('409: another write of the project is in progress: try again'); }
      window.__busy = true;
      try { await new Promise(r => setTimeout(r, 700)); return await real(...a); } finally { window.__busy = false; }
    };
  }
}"""


def written(page):
    page.wait_for_timeout(600)   # the delayed hit writes have started
    page.evaluate("async () => { await edIdle(); await Promise.all(Object.values(HG.queue || {})); await flushEvents(); }")
    page.wait_for_function("() => !window.__busy && !pendingWriteTracks().length", timeout=20000)


@pytest.mark.parametrize("what", list(ACTIONS))
def test_undo_and_redo_of_a_row_action_write_one_after_the_other(host, what):
    sid = sid_of(host)
    start, n0 = stored(host, sid), host.evaluate("() => S.undo.length")
    ACTIONS[what][1](host)
    host.wait_for_function("n => S.undo.length === n + 1", arg=n0)
    idle(host)
    done = stored(host, sid)
    host.evaluate(SLOW)
    for fn, want in (("undo", start), ("redo", done), ("undo", start)):
        host.evaluate("f => { window[f](); }", fn)
        written(host)
        assert host.evaluate("() => window.__collided") == [], f"{fn}: two writes at the same moment"
        assert host.evaluate("() => document.getElementById('stEvFail').classList.contains('hidden')"), fn
        now = stored(host, sid)
        for n in (A, B):
            assert [(e["t"], e["v"]) for e in now[n]["events"]] == [tuple(x) for x in host.evaluate("n => S.events[n].map(e => [e.t, e.v])", n)], (fn, n)
            for k in ("sensitivity", "vel_lo_db", "refine_lo_ms", "shift_samples"):
                d = PARAM_DEFAULTS.get(k, 0)
                assert (now[n]["params"].get(k) or d) == (want[n]["params"].get(k) or d), (fn, n, k)


@pytest.fixture
def joined(host_app, make_project, tmp_path):
    """Two DAW tracks with a Forget This each, then one DAW track: each file lacks the copy of the other's mark."""
    host_open(host_app, build(make_project, tmp_path, "Two"))
    take(host_app, rows(both=False))
    analyse(host_app)
    sens150(host_app)
    for n in (A, B):
        mark(host_app, n, 1.0, "Shift+K")
    take(host_app, rows(both=True, gen=2))
    host_app.wait_for_function("() => document.getElementById('hostLearnNote')")
    yield host_app
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.fault = ''; HT.rebuild(); HT.paint(); }")


def test_apply_learn_marks_refused_on_one_file_changes_no_file(joined):
    sid = sid_of(joined)
    edit_by_hand(joined)
    apply = lambda p: p.locator("#hostLearnNote a.hostLearnApply").click()
    before, undo0 = refused_changes_nothing(joined, sid, "learnAdopt", apply)
    joined.wait_for_function("() => document.querySelector('#hostLearnNote a.hostLearnApply')")   # still offered
    apply(joined)
    idle(joined)
    assert all(stored(joined, sid)[n]["learn"] != before[n]["learn"] for n in (A, B))
    assert joined.evaluate("() => S.undo.length") == undo0[0] + 1


@pytest.mark.parametrize("what", ["refine", "shift"])
def test_a_refused_way_back_shows_the_true_state_as_one_undo_step(host, what):
    sid = sid_of(host)
    fn, act = ACTIONS[what]
    before, n0 = stored(host, sid), host.evaluate("() => S.undo.length")
    plant(host, fn, {B: 1, A: 2})                                   # the first call for the first file runs, the way back is refused
    if what == "shift":
        plant(host, "setEvents", {A: 1})
    act(host)
    wait_until(lambda: host.evaluate("() => document.getElementById('stMsg').textContent") == PART, msg="the message names the file")
    idle(host)
    after = stored(host, sid)
    assert after[B] == before[B] and after[A] != before[A]
    assert host.evaluate("() => S.undo.length") == n0 + 1
