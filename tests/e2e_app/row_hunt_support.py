"""The rows of the row hunt: one DAW track with 2 or 3 audio files whose settings differ, and the checks that every action of the
page on such a row must pass (stored state, page state, undo and redo, exported spike positions).

`snapshot` reads what the service holds. `page_differs` compares the page with it. `diff` names what an action changed, per file, as
a set of words: "params.<key>", "learn", "note", "role", "hits.<field>", "hits" (the set of hit times). A test says which words each
file may and must show."""
import wave
from pathlib import Path

import numpy as np

from app_support import invoke
from helpers import synth_track, write_wav
from test_host_learn_row import BLEED, DUR, REAL, analyse, sens150
from test_host_page import host_open
from test_host_learn_row import take
from test_host_row_atomic import idle

NAMES = ("Kick In", "Kick Sub", "Kick Out")
CLIP_AT = 10.0   # file k of the row starts at k * 10 s of the song
EVENT_FIELDS = ("v", "cut", "filtered", "edited", "reviewed", "bleed", "deactivated", "keep", "added")

# the own settings of each file: every number differs between the files
OWN = {
    "Kick In": {"vel_lo_db": -40, "vel_hi_db": -6, "vel_cut_db": -30, "refine_lo_ms": -3, "refine_hi_ms": 9, "min_gap_ms": 25, "shift": 5},
    "Kick Sub": {"vel_lo_db": -33, "vel_hi_db": -3, "vel_cut_db": -36, "refine_lo_ms": -7, "refine_hi_ms": 15, "min_gap_ms": 35, "shift": 48},
    "Kick Out": {"vel_lo_db": -45, "vel_hi_db": -9, "vel_cut_db": -33, "refine_lo_ms": -4, "refine_hi_ms": 11, "min_gap_ms": 30, "shift": -20},
}


def build(make_project, tmp_path, names):
    src = tmp_path / "src_hunt"
    src.mkdir()
    on = sorted(REAL + BLEED)
    specs = []
    for k, n in enumerate(names):
        x, _ = synth_track(on, DUR, gains_db=[(-4.0 if t in REAL else -9.0) - 1.5 * k for t in on],
                           attacks_ms=[0.5 if t in REAL else 12.0 for t in on], phases=[0.0 if t in REAL else 0.35 for t in on])
        specs.append((n, write_wav(src / f"{n}.wav", x), "kick", 36, None))
    return make_project.builder.build_project(tmp_path / "projects_hunt", "Hunt", specs, "copied")


def rows(names, gen=1):
    clips = [{"src": n, "a": 0.0, "b": DUR, "s": CLIP_AT * k, "k": 1.0} for k, n in enumerate(names)]
    return {"gen": gen, "song_end": CLIP_AT * len(names), "gone": [], "rows": [{"id": "q1", "name": "Drums", "srcs": list(names), "clips": clips}]}


def open_row(page, make_project, tmp_path, count, sensitivity=True):
    """The page in host mode with one row of `count` analysed audio files."""
    names = list(NAMES[:count])
    host_open(page, build(make_project, tmp_path, names))
    take(page, rows(names))
    analyse(page)
    if sensitivity:
        sens150(page)
    idle(page)
    return names


def close_row(page):
    page.evaluate("() => { HT.rows = []; HT.gen = 0; HT.fault = ''; HT.rebuild(); HT.paint(); LN.refused = {}; }")


def own_settings(page, names):
    """Each file with its own shift, loudness range, cut, refine window and minimum gap, one hand velocity and one confirmed hit."""
    for i, n in enumerate(names):
        page.evaluate("""async ([n, o, i]) => {
          const { shift, ...rest } = o, t = S.tracks[n];
          Object.assign(t.params, rest);
          await B.paramsSet(S.sid, n, t.params);
          const r = await B.velocitySet(S.sid, n, t.params.vel_lo_db, t.params.vel_hi_db, t.params.vel_cut_db, loudSent(S.events[n]));
          const by = new Map(r.events.map(e => [e.id, e]));
          for (const e of S.events[n]) { const x = by.get(e.id); if (x) { e.v = x.v; if (x.cut) e.cut = true; else delete e.cut; } }
          markDirty(n);
          await pushEvents(n);
          await shiftApply(n, shift);
          await edCall(n, () => ({ ops: [{ op: 'velocity', index: 0, v: 33 + i, edited: true }, { op: 'review', index: 2, reviewed: true }] }));
          syncInspector(true);
        }""", [n, OWN[n], i])
    idle(page)
    page.evaluate("() => { S.undo = []; S.redo = []; }")


def settle(page):
    """Every write that the page started has ended."""
    page.wait_for_timeout(150)
    idle(page)
    page.evaluate("async () => { await LN.chain; await edIdle(); await flushEvents(); await Promise.all(Object.values(HG.queue || {})); if (_writing) await _writing; }")
    page.wait_for_function("() => !hgRepickBusy() && !SH.pending && !LN.pending && !_writing && !pendingWriteTracks().length", timeout=20000)


def snapshot(page, names):
    sid = page.evaluate("() => S.sid")
    tracks = invoke(page, "tracks_get", sid=sid)["tracks"]
    out = {}
    for n in names:
        t = tracks[n]
        out[n] = {"events": invoke(page, "events_get", sid=sid, name=n)["events"], "params": t.get("params") or {},
                  "learn": t.get("learn"), "note": t.get("note"), "role": t.get("role")}
    return out


def _hit(e):
    return tuple(bool(e.get(k)) if k != "v" else e.get(k) for k in EVENT_FIELDS)


def page_differs(page, names, stored=None):
    """The list of differences between the page and the stored state ([] when they agree)."""
    stored = stored or snapshot(page, names)
    out = []
    for n in names:
        got = page.evaluate("n => ({ events: S.events[n], params: S.tracks[n].params || {}, note: S.tracks[n].note, role: S.tracks[n].role })", n)
        a, b = got["events"], stored[n]["events"]
        if [e["t"] for e in a] != [e["t"] for e in b]:
            out.append(f"{n}: hit times page {[round(e['t'], 5) for e in a]} stored {[round(e['t'], 5) for e in b]}")
        else:
            for i, (x, y) in enumerate(zip(a, b)):
                if _hit(x) != _hit(y):
                    out.append(f"{n}: hit {i} " + ", ".join(f"{k} page {p!r} stored {s!r}" for k, p, s in zip(EVENT_FIELDS, _hit(x), _hit(y)) if p != s))
        for k, v in stored[n]["params"].items():
            if got["params"].get(k) != v:
                out.append(f"{n}: params.{k} page {got['params'].get(k)!r} stored {v!r}")
        for k in ("note", "role"):
            if got[k] != stored[n][k]:
                out.append(f"{n}: {k} page {got[k]!r} stored {stored[n][k]!r}")
    return out


def diff(before, after):
    """{file: set of words} of what differs between two snapshots."""
    out = {}
    for n in before:
        a, b, words = before[n], after[n], set()
        for k in set(a["params"]) | set(b["params"]):
            if a["params"].get(k) != b["params"].get(k):
                words.add(f"params.{k}")
        for k in ("learn", "note", "role"):
            if a[k] != b[k]:
                words.add(k)
        if [e["t"] for e in a["events"]] != [e["t"] for e in b["events"]]:
            words.add("hits")
        else:
            for x, y in zip(a["events"], b["events"]):
                for k, p, q in zip(EVENT_FIELDS, _hit(x), _hit(y)):
                    if p != q:
                        words.add(f"hits.{k}")
        if a["events"] != b["events"] and not words:
            # not user data: "rise" is a detector diagnostic (static/app.js normEvents), "id" is renumbered by a re-pick
            keys = {k for x, y in zip(a["events"], b["events"]) for k in set(x) | set(y) if x.get(k) != y.get(k)} - {"rise", "id"}
            if keys:
                words.add("other." + "+".join(sorted(keys)))
        out[n] = words
    return out


def spike_samples(path):
    """The sample positions of the spikes of a spike file (the first sample of each run of non-zero samples)."""
    with wave.open(str(path), "rb") as w:
        width, ch = w.getsampwidth(), w.getnchannels()
        raw = w.readframes(w.getnframes())
    a = np.frombuffer(raw, dtype=np.uint8).reshape(-1, width * ch)[:, :width]
    on = np.flatnonzero(a.any(axis=1))
    return [int(i) for k, i in enumerate(on) if k == 0 or i != on[k - 1] + 1]


def export_differs(page, names, tmp_path, stored=None):
    """Export the spike file of every file and compare its positions with the stored hits that are in the output."""
    stored = stored or snapshot(page, names)
    sid = page.evaluate("() => S.sid")
    dest = tmp_path / "out"
    dest.mkdir(exist_ok=True)
    r = invoke(page, "export_all", sid=sid, tracks=names, dest=str(dest), formats=["spikes"])
    assert not r.get("errors"), r
    out = []
    for n in names:
        sr = page.evaluate("n => S.tracks[n].sr", n)
        want = [round(e["t"] * sr) for e in stored[n]["events"]
                if not e.get("deactivated") and (not (e.get("cut") or e.get("bleed") or e.get("filtered")) or e.get("edited") or e.get("added") or e.get("keep"))]
        files = [Path(f) for f in r["files"] if Path(f).name.startswith(n + "_") and f.endswith(".wav")]
        assert len(files) == 1, (n, r["files"])
        got = spike_samples(files[0])
        if got != want:
            out.append(f"{n}: spikes {got} stored {want}")
    return out
