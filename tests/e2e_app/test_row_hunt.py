"""The row hunt: every action of the page on a DAW row with 2 and 3 audio files whose settings differ (shift, loudness range, cut,
refine window, minimum gap, a hand velocity, a confirmed hit).

For each cell of the table: every file gets the intended change and nothing else, the page shows the stored state, one Undo and one
Redo give the exact states, and the exported spike positions of each file are its own stored positions."""
import pytest

from app_support import inspect_track
from row_hunt_support import (NAMES, close_row, diff, export_differs, open_row, own_settings, page_differs, settle, snapshot)

HITS = {"hits", "hits.v", "hits.cut", "hits.filtered", "hits.edited", "hits.reviewed", "hits.deactivated", "hits.keep", "hits.added",
        "hits.bleed", "other"}


def field(page, names, cls, value):
    inspect_track(page, names[0])
    page.evaluate("""([c, v]) => { const f = document.querySelector('#insParams ' + c) || document.querySelector(c); if (f.type === 'checkbox') f.checked = v; else f.value = v;
      f.dispatchEvent(new Event('input')); f.dispatchEvent(new Event('change')); }""", [cls, value])


def select_hit(page, name, i):
    page.evaluate("""([n, i]) => { lnSetSel(null); S.sel = { track: n, index: i }; const t = S.events[n][i].t;
      S.playhead = HT.songTime(n, t); S.selTrack = HT.homeFor(n); drawInfo(); }""", [name, i])


def key(page, name, i, k):
    select_hit(page, name, i)
    page.keyboard.press(k)


def select_range(page, name, t0, t1):
    page.evaluate("([n, a, b]) => { S.sel = null; S.selTrack = HT.homeFor(n); lnSetSel(n, a, b); drawInfo(); }", [name, t0, t1])


def confirm(page, act):
    page.locator(f"#confirmActions button[data-act='{act}']").click(timeout=10000)


def box(page, names, i):
    """A box selection of hit i of the last two files."""
    page.evaluate("""([ns, i]) => { lnSetSel(null); const m = new Map(ns.map(n => [n, new Set([S.events[n][i].id])]));
      hsetApply(m, { track: ns[0], id: S.events[ns[0]][i].id }); }""", [names[-2:], i])


def a_range_delete(p, ns):
    select_range(p, ns[1], 0.45, 1.6)
    p.keyboard.press("Delete")


def a_range_nudge(p, ns):
    select_range(p, ns[1], 0.45, 1.6)
    p.keyboard.press(".")


def a_add(p, ns):
    p.evaluate("([n]) => { lnSetSel(null); S.sel = null; setSelTrack(HT.homeFor(n)); S.playhead = HT.songTime(n, 0.25); }", [ns[1]])
    p.keyboard.press("H")


def a_reanalyze_range(p, ns):
    select_range(p, ns[1], 0.45, 1.6)
    p.keyboard.press("Shift+R")


def a_preset(p, ns):
    p.evaluate("""() => { window.__preset = hdLoadPreset({ name: 'Hunt', roles: { kick: { notes: [40], params: { min_gap_ms: 50 } } } }); }""")
    confirm(p, "load")
    p.evaluate("() => window.__preset")


def a_loud_drag(p, ns):
    inspect_track(p, ns[0])
    p.wait_for_function("n => { const s = DSHist.state(); return s.name === n && s.loud && s.loud.width > 0 && s.loud.n > 0; }", arg=ns[0])
    canvas = p.locator("#insParams .hgLoudCanvas")
    canvas.scroll_into_view_if_needed()
    st, b = p.evaluate("() => DSHist.state().loud"), canvas.bounding_box()
    p.mouse.move(b["x"] + st["xCeiling"], b["y"] + 20)
    p.mouse.down()
    p.mouse.move(b["x"] + st["xCeiling"] - 25, b["y"] + 20, steps=4)
    p.mouse.up()


# id -> (the action, the files that change, the words that each of them may show, the words that each of them must show)
ROW, ONE = "row", "one"   # every file of the row; the second file only
# #555: one loudness change gives every file the same floor, ceiling and cut (hgVelCommit, static/histograms.js)
LOUD = {"params.vel_lo_db", "params.vel_hi_db", "params.vel_cut_db", "hits.v", "hits.cut"}
ACTIONS = {
    "sensitivity": (lambda p, ns: field(p, ns, ".pSens", "60"), ROW, {"params.sensitivity", "params.thresholds", "params.weak_signal"} | HITS, {"params.sensitivity"}),
    "floor": (lambda p, ns: field(p, ns, ".pVLo", "-20"), ROW, LOUD, {"params.vel_lo_db", "hits.v"}),
    "ceiling": (lambda p, ns: field(p, ns, ".pVHi", "-1"), ROW, LOUD, {"params.vel_hi_db"}),
    "cut": (lambda p, ns: field(p, ns, ".pVCut", "-25"), ROW, LOUD, {"params.vel_cut_db"}),
    "cut-off": (lambda p, ns: field(p, ns, ".pVCut", ""), ROW, LOUD, {"params.vel_cut_db", "hits.cut"}),
    "loud-handle": (a_loud_drag, ROW, LOUD, set()),
    "refine-before": (lambda p, ns: field(p, ns, ".pRefineLo", "-5"), ROW, {"params.refine_lo_ms"}, {"params.refine_lo_ms"}),
    "refine-after": (lambda p, ns: field(p, ns, ".pRefineHi", "13"), ROW, {"params.refine_hi_ms"}, {"params.refine_hi_ms"}),
    "shift": (lambda p, ns: field(p, ns, ".pShift", "100"), ROW, {"params.shift_samples", "hits"}, {"params.shift_samples", "hits"}),
    "note": (lambda p, ns: field(p, ns, ".pNoteNum", "40"), ROW, {"note"}, {"note"}),
    "role": (lambda p, ns: (inspect_track(p, ns[0]), p.select_option("#insRoleSel", "snare")), ROW,
             {"role", "note", "params.sensitivity", "params.thresholds", "params.weak_signal"} | HITS, {"role"}),
    "preset": (a_preset, ROW, {"note", "params.min_gap_ms"}, {"note", "params.min_gap_ms"}),
    "learn-this": (lambda p, ns: key(p, ns[0], 0, "K"), ROW, {"learn"} | HITS - {"hits"}, {"learn"}),   # no hit goes (guide, chapter 11)
    "forget-this": (lambda p, ns: key(p, ns[0], 1, "Shift+K"), ROW, {"learn"} | HITS - {"hits"}, {"learn"}),   # grey, not gone
    "delete": (lambda p, ns: key(p, ns[1], 4, "Delete"), ONE, {"hits"}, {"hits"}),
    "nudge": (lambda p, ns: key(p, ns[1], 4, "."), ONE, {"hits", "hits.edited"}, {"hits"}),
    "add": (a_add, ONE, {"hits"}, {"hits"}),
    "toggle": (lambda p, ns: key(p, ns[1], 4, "x"), ONE, {"hits.deactivated", "hits.keep", "other"}, {"hits.deactivated"}),
    "range-delete": (a_range_delete, ONE, {"hits"}, {"hits"}),
    "range-nudge": (a_range_nudge, ONE, {"hits", "hits.edited"}, {"hits"}),
    "box-delete": (lambda p, ns: (box(p, ns, 4), p.keyboard.press("Delete")), "last2", {"hits"}, {"hits"}),
    "box-nudge": (lambda p, ns: (box(p, ns, 4), p.keyboard.press(".")), "last2", {"hits", "hits.edited"}, {"hits"}),
    "reanalyze-range": (a_reanalyze_range, ONE, HITS, set()),
}
NO_UNDO = {"note"}   # a note has no undo step, also in the standalone app


@pytest.fixture(params=[2, 3], ids=["2files", "3files"])
def row(host_app, make_project, tmp_path, request):
    names = open_row(host_app, make_project, tmp_path, request.param)
    own_settings(host_app, names)
    yield host_app, names
    close_row(host_app)


def check(page, names, tmp_path, what):
    act, files, may, must = ACTIONS[what]
    before = snapshot(page, names)
    assert page_differs(page, names, before) == [], "the start"
    act(page, names)
    settle(page)
    after = snapshot(page, names)
    changed = diff(before, after)
    scope = names if files == ROW else [names[1]] if files == ONE else names[-2:]
    bad = []
    for n in names:
        if n in scope:
            if changed[n] - may:
                bad.append(f"{n}: changed beyond the action: {sorted(changed[n] - may)}")
            if must - changed[n]:
                bad.append(f"{n}: did not get the change: {sorted(must - changed[n])}")
        elif changed[n]:
            bad.append(f"{n}: not in the action, changed {sorted(changed[n])}")
    bad += ["page: " + x for x in page_differs(page, names, after)]
    bad += ["export: " + x for x in export_differs(page, names, tmp_path, after)]
    if what not in NO_UNDO:
        for fn, want in (("undo", before), ("redo", after), ("undo", before)):
            page.evaluate("f => { window[f](); }", fn)
            settle(page)
            now = snapshot(page, names)
            bad += [f"{fn}: {n}: {sorted(w)} differ from the state {'before' if fn == 'undo' else 'after'} the action" for n, w in diff(want, now).items() if w]
            bad += [f"{fn}: page: " + x for x in page_differs(page, names, now)]
    return bad, before, after


# the files of the row have their own refine window and were not analysed with it: see test_row_hunt_more.py
WHY = "found by the row hunt: Learn This and Forget This remove hits when the refine window changed since the last analysis"
RED = {"learn-this": WHY, "forget-this": WHY}


@pytest.mark.parametrize("what", [pytest.param(w, marks=pytest.mark.xfail(strict=True, reason=RED[w])) if w in RED else w for w in ACTIONS])
def test_the_action_changes_the_files_it_names_and_nothing_else(row, tmp_path, what):
    page, names = row
    bad, before, after = check(page, names, tmp_path, what)
    assert bad == [], "\n".join(bad)
    if what == "shift":
        for n in names:
            sr = page.evaluate("n => S.tracks[n].sr", n)
            old = before[n]["params"]["shift_samples"]
            assert [round(e["t"] * sr) for e in after[n]["events"]] == [round(e["t"] * sr) - old + 100 for e in before[n]["events"]], n
