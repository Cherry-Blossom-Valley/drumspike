"""The row hunt: a planted slow write and a planted refusal under each action of a DAW row with 2 and 3 audio files.

Slow: the service takes one writer per project; the planted writes take 700 ms and refuse a second writer as the service does.
The second action starts while the first one is still on its way. Both must be stored on every file.
Refusal: the service refuses the write of the LAST file of the row. Either no file changes, or one Undo takes the part back."""
import pytest

from row_hunt_support import close_row, diff, open_row, own_settings, page_differs, settle, snapshot
from test_row_hunt import ACTIONS

# the calls that take the one-writer guard of the service (crates/app: begin_write)
SLOW = """() => {
  window.__busy = false; window.__collided = []; window.__writes = 0;
  for (const fn of ['setEvents', 'paramsSet', 'velocitySet', 'shiftSet', 'repick', 'trackSetRole']) {
    const real = B[fn];
    B[fn] = async (...a) => {
      if (fn === 'repick' && !a[3]) return real(...a);
      if (window.__busy) { window.__collided.push(fn); throw new Error('409: another write of the project is in progress: try again'); }
      window.__busy = true; window.__writes++;
      try { await new Promise(r => setTimeout(r, 700)); return await real(...a); } finally { window.__busy = false; }
    };
  }
}"""

REFUSE = """([fn, track]) => {
  const real = B[fn];
  window.__refused = 0;
  B[fn] = async (...a) => {
    if (a[1] === track && (fn !== 'repick' || a[3])) { window.__refused++; throw new Error('500: planted refusal'); }
    return real(...a);
  };
}"""


@pytest.fixture(params=[2, 3], ids=["2files", "3files"])
def row(host_app, make_project, tmp_path, request):
    names = open_row(host_app, make_project, tmp_path, request.param)
    own_settings(host_app, names)
    yield host_app, names
    close_row(host_app)


def done(page):
    page.wait_for_timeout(900)
    page.wait_for_function("() => !window.__busy", timeout=30000)
    settle(page)
    page.wait_for_timeout(900)
    page.wait_for_function("() => !window.__busy && !pendingWriteTracks().length", timeout=30000)


SECOND = ["shift", "refine-before", "floor", "cut", "sensitivity", "preset", "role", "note"]   # not K: a delete that lands later takes the selection, K says so


@pytest.mark.parametrize("what", SECOND)
def test_an_action_right_after_a_hit_edit_loses_neither_of_them(row, what):
    page, names = row
    act, _, _, must = ACTIONS[what]
    before = snapshot(page, names)
    page.evaluate(SLOW)
    ACTIONS["delete"][0](page, names)   # its write goes out 400 ms later
    act(page, names)
    done(page)
    after = snapshot(page, names)
    changed = diff(before, after)
    # a deleted hit changes the set of hits, so the diff of that file names no single hit field
    bad = [f"{n}: did not get {sorted(must - changed[n])}" for n in names
           if {w for w in must if not (n == names[1] and w.startswith("hits"))} - changed[n]]
    gone = before[names[1]]["events"][4]["t"]
    # a re-pick and a role change detect again, and may find the hit again; a shift moves every hit
    if what not in ("sensitivity", "role", "shift") and any(abs(e["t"] - gone) < 0.002 for e in after[names[1]]["events"]):
        bad.append(f"the deleted hit of {names[1]} at {gone:.3f} s is back")
    bad += page_differs(page, names, after)
    assert bad == [], "\n".join(bad) + f"\ncollided: {page.evaluate('window.__collided')}"


@pytest.mark.parametrize("what", ["shift", "refine-before", "floor", "sensitivity"])
def test_an_undo_right_after_a_hit_edit_is_done_or_stays_to_do(row, what):
    page, names = row
    start = snapshot(page, names)
    ACTIONS[what][0](page, names)
    settle(page)
    changed = snapshot(page, names)
    page.evaluate(SLOW)
    # the undo of the action while a delayed hit write of another track is waiting
    page.evaluate("""n => { S.events[n] = S.events[n].slice(); markDirty(n); }""", names[1])
    page.wait_for_timeout(450)
    steps = page.evaluate("S.undo.length")
    page.evaluate("() => { undo(); }")
    done(page)
    now = snapshot(page, names)
    # a refused undo (a message says so) leaves every file as it was and the step on the stack
    refused = page.evaluate("S.undo.length") == steps
    want, word = (changed, "the changed state (the undo was refused)") if refused else (start, "the start")
    bad = [f"{n}: {sorted(w)} differ from {word}" for n, w in diff(want, now).items() if w]
    bad += page_differs(page, names, now)
    assert bad == [], "\n".join(bad) + f"\ncollided: {page.evaluate('window.__collided')}; changed {diff(start, changed)}"


# action -> the service call that the page makes for each file
REFUSALS = {"shift": "shiftSet", "refine-before": "paramsSet", "floor": "velocitySet", "cut-off": "velocitySet",
            "sensitivity": "repick", "preset": "paramsSet", "role": "trackSetRole", "note": "setNote", "learn-this": "learnAdopt",
            "box-delete": "eventsEdit"}


NOTE = pytest.param("note", marks=pytest.mark.xfail(strict=True, reason="found by the row hunt: a refused note of one file "
                    "leaves the files before it changed, with no undo step"))


@pytest.mark.parametrize("what", [NOTE if w == "note" else w for w in REFUSALS])
def test_a_refused_last_file_leaves_no_file_changed_or_one_undo_takes_it_back(row, what):
    page, names = row
    act = ACTIONS[what][0]
    before = snapshot(page, names)
    page.evaluate(REFUSE, [REFUSALS[what], names[-1]])
    act(page, names)
    page.wait_for_timeout(1200)
    settle(page)
    assert page.evaluate("window.__refused") >= 1, "the planted refusal was reached"
    mid = snapshot(page, names)
    bad = ["page: " + x for x in page_differs(page, names, mid)]
    part = {n: w for n, w in diff(before, mid).items() if w}
    if part:
        steps = page.evaluate("S.undo.length")
        page.evaluate("() => { undo(); }")
        settle(page)
        back = snapshot(page, names)
        left = {n: sorted(w) for n, w in diff(before, back).items() if w}
        if left:
            bad.append(f"refused on {names[-1]}; changed {({n: sorted(w) for n, w in part.items()})}; {steps} undo steps; still changed after Undo {left}")
    assert bad == [], "\n".join(bad)
