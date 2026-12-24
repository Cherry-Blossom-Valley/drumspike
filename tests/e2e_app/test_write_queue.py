"""#900: the page's writes of a project go out one at a time (#899), also a hit edit behind a waiting write, and a project that is closed
with "Discard changes" takes its waiting writes with it.

The page emulates the service: one writer per project, and a write that takes its time."""
from app_support import edits_done, invoke, open_project, wait_until
from test_host_learn_row import host, sid_of  # noqa: F401
from test_host_row_atomic import ACTIONS, A, B, idle, stored

SLOW = """fns => {
  window.__busy = false; window.__collided = []; window.__sent = [];
  for (const fn of fns) {
    const real = B[fn];
    B[fn] = async (...a) => {
      if (window.__busy) { window.__collided.push(fn); throw Object.assign(new Error('another write of the project is in progress: try again'), { status: 409 }); }
      window.__busy = true;
      try { await new Promise(r => setTimeout(r, 900)); window.__sent.push([fn, a[1]]); return await real(...a); } finally { window.__busy = false; }
    };
  }
}"""


def test_a_hit_edit_behind_a_waiting_undo_write_is_stored(host):
    sid = sid_of(host)
    n0 = host.evaluate("() => S.undo.length")
    ACTIONS["loudness"][1](host)
    host.wait_for_function("n => S.undo.length === n + 1", arg=n0)
    idle(host)
    host.evaluate(SLOW, ["setEvents", "velocitySet", "eventsEdit"])
    host.evaluate("async n => { await undo(); await edCall(n, () => ({ ops: [{ op: 'velocity', index: 0, v: 33, edited: true }] })); }", A)
    page_hits = "n => S.events[n].map(e => [e.t, e.v])"
    host.wait_for_timeout(600)
    idle(host)
    host.wait_for_function("() => !window.__busy && !pendingWriteTracks().length", timeout=20000)
    assert host.evaluate("() => window.__collided") == [], "two writes at the same moment"
    assert host.evaluate("() => document.getElementById('stEvFail').classList.contains('hidden')")
    now = stored(host, sid)
    assert now[A]["events"][0]["v"] == 33, "the edit is stored"
    for n in (A, B):
        assert [[e["t"], e["v"]] for e in now[n]["events"]] == host.evaluate(page_hits, n)


def test_discard_changes_drops_the_waiting_writes_of_the_project(app, make_project):
    sid = open_project(app, make_project(seconds=4.0))
    app.evaluate(SLOW, ["setEvents"])
    app.evaluate("() => { markDirty('Kick In'); markDirty('Snare Top'); }")
    app.wait_for_timeout(600)                                        # one write is out, the other one waits
    app.evaluate("() => { window.__closed = closeProject(S.sid, 'the project'); }")
    app.locator("#confirmActions button", has_text="Discard changes").click()
    app.evaluate("() => window.__closed")
    app.wait_for_timeout(2500)
    app.wait_for_function("() => !window.__busy")
    assert app.evaluate("() => window.__sent.map(c => c[1])") == ["Kick In"], "the waiting write is not sent"
    assert app.evaluate("() => document.getElementById('stEvFail').classList.contains('hidden')"), "no refused-write banner"
    assert app.evaluate("() => pendingWriteTracks()") == [], "nothing comes back for the closed project"
    assert app.evaluate("() => document.getElementById('stMsg').textContent").startswith("Closed")
