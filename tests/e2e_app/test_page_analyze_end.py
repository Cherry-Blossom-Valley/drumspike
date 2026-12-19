"""#771: a run started from the page (Analyze, then Re-analyze in the modal) ends cleanly.

In LUNA the service finished in 2 s, but the status line kept "Analysis queued…" for minutes: the page set that text at the start of
the run and no end of the run took it off. These tests press the real buttons (Analyze All, the Re-analyze button of the modal) on a
project whose tracks have hits and wait for the end of the run, standalone and in host mode. The plugin side (the page job reaches the
detected copy of Compare, the switch lights) is the stage editor-page-analyze of plugins/ara/check.py."""
from pathlib import Path

from app_support import open_project

FOUR = (("Kick In", "kick", 36), ("Snare Top", "snare", 38), ("Tom 1", "tom", 48), ("Overhead L", "cymbal", 49))
QUEUED = "Analysis queued…"


def _host_open(page, folder):
    """The host opens the project (the shell does it in the plugin); an unsaved project of an earlier test is let go."""
    page.evaluate("f => { window.__open = openProjectPath(f); }", str(folder))
    want = Path(folder).resolve()
    for _ in range(150):
        page.evaluate("""() => { const b = [...document.querySelectorAll('#confirmActions button')].find(b => b.dataset.act === 'skip'); if (b) b.click(); }""")
        got = page.evaluate("async () => S.sid ? (await B.projectGet(S.sid).catch(() => null))?.folder ?? null : null")
        if got and Path(got).resolve() == want and page.evaluate("() => S.loaded > 0"):
            break
        page.wait_for_timeout(100)
    else:
        raise AssertionError(f"the project did not open: {got}")
    page.wait_for_function("() => !FR.raf && FR.flags === 0")


def _run_twice(page):
    """First run (no hits yet: no modal), then a Re-analyze through the modal; returns the status text at the end of the second run."""
    page.click("#analyzeAllBtn")
    page.wait_for_function("() => S.order.length > 0 && S.order.every(n => (S.events[n] || []).length > 0) && !analysisRunning", timeout=60000)
    page.click("#analyzeAllBtn")
    page.wait_for_selector("#confirmModal:not(.hidden)")
    assert page.locator("#confirmActions button[data-act=go]").inner_text() == "Re-analyze"
    page.click("#confirmActions button[data-act=go]")
    page.wait_for_function("() => document.querySelector('#stMsg').textContent === 'Analysis queued…' || analysisRunning === false", timeout=5000)
    page.wait_for_function("() => analysisRunning === false", timeout=60000)
    page.wait_for_timeout(400)   # the end of the run settles (the bar leaves 1.5 s later; the status line must not wait for that)
    return page.evaluate("() => document.querySelector('#stMsg').textContent")


def test_the_status_line_leaves_queued_when_a_standalone_run_ends(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    text = _run_twice(app)
    assert text != QUEUED, "the status line still says the run is queued"


def test_the_status_line_leaves_queued_when_a_host_run_ends(host_app, make_project):
    _host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    text = _run_twice(host_app)
    assert text != QUEUED, "the status line still says the run is queued"
    assert host_app.evaluate("() => document.querySelector('#progressWrap').classList.contains('hidden') || document.querySelector('#progressWrap').classList.contains('done')")
