"""#745: the Compare switch and the delivered state of the plugin page (as in Melodyne).

The plugin owns the state (plugins/ara/check.py, stages editor-compare and editor-compare-fault): with Compare on its service answers with the detected hits, the
page reads them again (the event plugin-reload), and an edit is refused. static/hostcompare.js is the icon, its tooltip, the status lines and the delivered icon on
the Export arrow. Here a stand-in plugin does what the plugin does, on the real service of the test bridge: it swaps the stored hits of every track for the
detected ones (and back) and the page loads the project again. The tests prove the user-visible result: the lanes show the detected hits, the preview plays the hit
that the lanes show, an edit while Compare is on is refused with a status line and changes nothing, no edit is lost when Compare goes off, the delivered icon follows
the state of the handles, and the standalone page has none of it. The pictures go to test-shots/."""
import pytest

from app_support import open_project, shot_dir
from layout_audit import audit
from test_host_page import FOUR, analyzed, host_open

REFUSAL = "Compare shows the detected hits: switch it off to edit"

PLUGIN = """() => {
  const st = { on: false, stash: {}, detected: {}, calls: [], edits: 1 };
  window.__plugin = st;
  const answer = (reason = "") => ({ available: true, on: st.on, tracks: S.order.length, edits: st.edits, reason });
  B.hostCompare = async on => {
    st.calls.push(on === undefined ? "ask" : on);
    if (typeof on !== "boolean" || on === st.on) return answer();
    if (on) {
      for (const n of S.order) { st.stash[n] = (await B.events(S.sid, n)).events; await B.setEvents(S.sid, n, { events: st.detected[n] }); }
    } else {
      for (const n of Object.keys(st.stash)) await B.setEvents(S.sid, n, { events: st.stash[n] });
      st.stash = {};
    }
    st.on = on;
    await loadProject();   // the plugin tells the page to read the project again
    return answer();
  };
  const edit = B.eventsEdit;
  B.eventsEdit = async (...a) => { if (st.on) { st.calls.push("edit-refused"); throw new Error("409: " + %r); } return edit.apply(B, a); };
  window.__aud = [];
  B.hostAudition = async o => { window.__aud.push(o); return { played: true, reason: "playing", seconds: 0.28 }; };
}""" % REFUSAL


def times(page, name):
    return page.evaluate("n => S.events[n].map(e => +e.t.toFixed(6))", name)


@pytest.fixture
def host(host_app, make_project):
    analyzed(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.set_viewport_size({"width": 1316, "height": 420})
    host_app.evaluate(PLUGIN)
    # the detected hits of the plugin: the hits as the analysis gave them; then the user deletes one hit of the first track by hand
    host_app.evaluate("""async () => { const st = window.__plugin;
      for (const n of S.order) st.detected[n] = (await B.events(S.sid, n)).events;
      const n = S.order[0]; await B.eventsEdit(S.sid, n, [{ op: "delete", index: 1 }]); await loadProject(); }""")
    host_app.wait_for_function("() => !FR.raf && FR.flags === 0")
    yield host_app
    host_app.evaluate("() => { CMP.apply({ available: false, on: false, edits: 0, reason: '' }); CMP.delivered = 'none'; CMP.paint(); }")
    host_app.set_viewport_size({"width": 1600, "height": 800})


def test_the_icon_toggle_shows_the_detected_hits_and_brings_the_edits_back(host):
    name = host.evaluate("() => S.order[0]")
    edited = times(host, name)
    detected = host.evaluate("([n]) => window.__plugin.detected[n].map(e => +e.t.toFixed(6))", [name])
    assert len(detected) == len(edited) + 1 and detected != edited
    btn = host.locator("#compareBtn")
    assert btn.count() == 1 and btn.evaluate("e => e.querySelector('svg') !== null && e.textContent.trim() === ''"), "an icon button with no text"
    assert btn.get_attribute("aria-pressed") == "false" and btn.is_disabled(), "before the plugin says it has detected hits the icon waits"
    host.evaluate("() => CMP.apply({ available: true, on: false, tracks: 4, edits: 1, reason: '' })")
    title = btn.get_attribute("title")
    assert "Compare" in title and "none is lost" in title and "1 track has edits" in title and not btn.is_disabled()
    btn.click()
    host.wait_for_function("() => document.body.classList.contains('cmpOn') && !FR.raf && FR.flags === 0")
    assert times(host, name) == detected, "the lanes show the detected hits"
    assert btn.get_attribute("aria-pressed") == "true" and "cannot edit" in btn.get_attribute("title")
    assert host.evaluate("() => document.querySelector('#stMsg').textContent") == "Compare: the hits as detected. Your edits are kept."
    host.screenshot(path=str(shot_dir("host-compare-on-1316x420.png")))
    btn.click()
    host.wait_for_function("() => !document.body.classList.contains('cmpOn')")
    host.wait_for_function("([n, k]) => S.events[n]?.length === k", arg=[name, len(edited)])
    assert times(host, name) == edited, "the edits are back, none lost"
    assert host.evaluate("() => document.querySelector('#stMsg').textContent") == "Compare is off: your edits are back."
    assert host.evaluate("() => window.__plugin.calls") == [True, False]


def test_the_preview_plays_the_hit_that_the_lanes_show(host):
    name = host.evaluate("() => S.order[0]")
    gone = host.evaluate("([n]) => window.__plugin.detected[n][1].t", [name])   # the hit that the user deleted
    host.evaluate("() => CMP.apply({ available: true, on: false, tracks: 4, edits: 1, reason: '' })")
    host.click("#compareBtn")
    host.wait_for_function("() => document.body.classList.contains('cmpOn') && !FR.raf && FR.flags === 0")
    host.evaluate("([n]) => { S.sel = { track: n, index: 1 }; audition(false); }", [name])
    host.wait_for_function("() => window.__aud.length === 1")
    o = host.evaluate("() => window.__aud[0]")
    assert o["track"] == name and o["start"] == pytest.approx(max(0.0, gone - 0.030), abs=1e-6), "the preview window is at the detected hit"


def test_an_edit_while_compare_is_on_is_refused_with_a_status_line_and_changes_nothing(host):
    name = host.evaluate("() => S.order[0]")
    edited = times(host, name)
    host.evaluate("() => CMP.apply({ available: true, on: false, tracks: 4, edits: 1, reason: '' })")
    host.click("#compareBtn")
    host.wait_for_function("() => document.body.classList.contains('cmpOn') && !FR.raf && FR.flags === 0")
    shown = times(host, name)
    host.evaluate("([n]) => { setMsg(''); S.sel = { track: n, index: 2 }; }", [name])
    host.evaluate("([n]) => edCall(n, evs => ({ ops: [{ op: 'delete', index: 2 }], drop: [evs[2].id], sel: null }))", [name])
    host.wait_for_function("t => document.querySelector('#stMsg').textContent === t", arg=f"Edit: {REFUSAL}")
    assert "edit-refused" in host.evaluate("() => window.__plugin.calls")
    assert times(host, name) == shown, "the hits are as they were"
    host.click("#compareBtn")
    host.wait_for_function("([n, k]) => S.events[n]?.length === k", arg=[name, len(edited)])
    assert times(host, name) == edited, "after Compare the edits are exactly the edits of before"


def test_compare_says_why_it_does_nothing(host):
    host.evaluate("() => CMP.apply({ available: false, on: false, tracks: 0, edits: 0, reason: 'no-detected' })")
    btn = host.locator("#compareBtn")
    assert btn.is_disabled() and btn.get_attribute("title") == "Analyze once to compare"
    host.evaluate("() => CMP.apply({ available: true, on: false, tracks: 4, edits: 0, reason: 'busy' })")
    assert not btn.is_disabled() and btn.get_attribute("title") == "Compare: the plugin was analyzing. Press to try again."
    # a press that the plugin answers with a reason says it in the status line, and Compare stays off
    host.evaluate("() => { CMP.apply({ available: true, on: false, tracks: 4, edits: 0, reason: '' }); B.hostCompare = async () => ({ available: true, on: false, tracks: 4, edits: 0, reason: 'busy' }); }")
    host.click("#compareBtn")
    host.wait_for_function("() => document.querySelector('#stMsg').textContent === 'Compare: the plugin is analyzing'")
    assert btn.get_attribute("aria-pressed") == "false"
    # a refused call is an error line
    host.evaluate("() => { CMP.apply({ available: true, on: false, tracks: 4, edits: 0, reason: '' }); B.hostCompare = async () => { throw new Error('500: no service'); }; }")
    host.click("#compareBtn")
    host.wait_for_function("() => document.querySelector('#stMsg').textContent === 'Compare: no service'")
    assert not host.evaluate("() => CMP.busy")


def test_a_busy_answer_does_not_keep_compare_disabled_when_the_round_ends(host):
    """#940: the plugin sends no event when its round or job ends, so a stored "busy" must not dim the button."""
    host.evaluate("""() => { CMP.apply({ available: true, on: false, tracks: 4, edits: 1, reason: '' });
      const real = B.hostCompare;   // the round runs for the first press only, then it ends with no event
      B.hostCompare = async () => { B.hostCompare = real; return { available: true, on: false, tracks: 4, edits: 1, reason: 'busy' }; }; }""")
    btn = host.locator("#compareBtn")
    btn.click()
    host.wait_for_function("() => document.querySelector('#stMsg').textContent === 'Compare: the plugin is analyzing'")
    assert not btn.is_disabled(), "the button takes the next press"
    assert btn.get_attribute("title") == "Compare: the plugin was analyzing. Press to try again."
    btn.click()
    host.wait_for_function("() => document.body.classList.contains('cmpOn') && !FR.raf && FR.flags === 0")
    btn.click()
    host.wait_for_function("() => !document.body.classList.contains('cmpOn')")


def test_the_plugin_ends_compare_by_itself_when_it_analyses_again(host):
    host.evaluate("() => CMP.apply({ available: true, on: true, tracks: 4, edits: 1, reason: '' })")
    assert host.evaluate("() => document.body.classList.contains('cmpOn')")
    host.evaluate("() => { setMsg(''); CMP.event({ available: true, on: false, tracks: 4, edits: 0, reason: 'a round of the plugin started: Compare is off' }); }")
    assert host.evaluate("() => document.querySelector('#stMsg').textContent") == "Compare is off: the plugin analyzed again."
    assert not host.evaluate("() => document.body.classList.contains('cmpOn')") and host.locator("#compareBtn").get_attribute("aria-pressed") == "false"
    # an answer that is no state changes nothing
    assert host.evaluate("() => CMP.apply(null) || CMP.apply({ on: 'yes' })") is False


def payload(delivered):
    ids = [("q1", "Drums"), ("s3", FOUR[3][0])]
    srcs = {"q1": [FOUR[0][0], FOUR[1][0], FOUR[2][0]], "s3": [FOUR[3][0]]}
    ready = {"state": "ready", "n": 1, "why": ""}
    off = {"state": "off", "n": 0, "why": "press to prepare"}
    return {"gen": 1, "rows": [{"id": i, "name": n, "srcs": srcs[i], "midi": ready, "spike": off, "audio": off} for i, n in ids], "merged": ready,
            "used": {"spike": False, "audio": False}, "hint": "Drop at the start of the session, not at the clip", "delivered": delivered}


def test_the_delivered_icon_on_the_export_arrow_follows_the_state_of_the_handles(host):
    host.evaluate("() => { DLV.st = null; DLV.ready = false; DLV.init(); }")
    ex = host.locator("#exportAllBtn")
    base = ex.evaluate("e => e.dataset.cmpTitle")
    words = {"none": "Nothing delivered yet.", "current": "Delivered: the DAW has the last result.", "changed": "Changed since the last delivery: deliver again."}
    got = {}
    for gen, state in enumerate(["none", "current", "changed", "current"], start=1):
        host.evaluate("p => DLV.take(p)", {**payload(state), "gen": gen})
        assert ex.get_attribute("data-delivered") == state
        assert ex.get_attribute("title") == f"{base}\n{words[state]}"
        icon = host.evaluate("() => { const s = getComputedStyle(document.getElementById('exportAllBtn'), '::after'); return [s.content, s.width, s.backgroundColor]; }")
        got[state] = icon
        if state != "none":
            assert icon[0] != "none" and icon[1] == "9px", icon
        else:
            assert icon[0] == "none", icon
    assert got["current"][2] != got["changed"][2], "two states, two looks"
    host.screenshot(path=str(shot_dir("host-delivered-changed-1316x420.png")))
    # an older answer (the plugin counts its states) does not set the icon back
    host.evaluate("p => DLV.take(p)", {**payload("changed"), "gen": 6})
    host.evaluate("p => DLV.take(p)", {**payload("none"), "gen": 5})
    assert ex.get_attribute("data-delivered") == "changed"
    host.evaluate("() => { DLV.st = null; DLV.paint(); }")


@pytest.mark.parametrize("size", [(1316, 420), (1000, 320)])
def test_nothing_is_cut_or_overlaps_with_compare_on_and_the_icon_changed(host, size):
    host.set_viewport_size({"width": size[0], "height": size[1]})
    host.evaluate("() => { DLV.st = null; DLV.ready = false; DLV.init(); }")
    host.evaluate("p => DLV.take(p)", payload("changed"))
    host.evaluate("() => CMP.apply({ available: true, on: true, tracks: 4, edits: 1, reason: '' })")
    host.wait_for_function("() => !FR.raf && FR.flags === 0")
    res = audit(host)
    assert res["findings"] == [], res["findings"]
    bar = host.evaluate("""() => { const t = document.getElementById('topbar').getBoundingClientRect(), b = document.getElementById('compareBtn').getBoundingClientRect(),
      x = document.getElementById('exportAllBtn').getBoundingClientRect(); return { top: t.top, bottom: t.bottom, right: t.right, b: [b.left, b.right, b.top, b.bottom], x: [x.left, x.right], w: innerWidth }; }""")
    assert bar["b"][1] <= bar["w"] and bar["b"][2] >= bar["top"] and bar["b"][3] <= bar["bottom"], bar
    assert bar["b"][1] <= bar["x"][0] + 1 or bar["b"][0] >= bar["x"][1] - 1, "the two buttons do not overlap"
    host.screenshot(path=str(shot_dir(f"host-compare-{size[0]}x{size[1]}.png")))
    host.evaluate("() => { DLV.st = null; DLV.paint(); }")


def test_the_top_bar_keeps_at_most_8_controls_with_the_compare_icon(host):
    from test_host_strip import CONTROLS
    host.set_viewport_size({"width": 900, "height": 180})
    host.wait_for_function("() => !FR.raf && FR.flags === 0")
    got = host.evaluate(CONTROLS)
    assert "compareBtn" in got and len(got) <= 8, got


def test_the_standalone_page_has_no_compare_icon_no_style_and_no_delivered_mark(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    assert app.locator("#compareBtn").count() == 0 and app.locator("#compareStyle").count() == 0
    assert app.evaluate("() => CMP.init()") is False and app.locator("#compareBtn").count() == 0
    assert app.evaluate("() => document.getElementById('exportAllBtn').dataset.delivered === undefined && !document.body.classList.contains('cmpOn')")
    title = app.evaluate("() => document.getElementById('exportAllBtn').title")
    assert "Delivered" not in title and "delivery" not in title
    app.evaluate("() => CMP.delivery({ delivered: 'changed' })")   # a payload of a plugin does nothing to the standalone page when it never arrives: the mark is only painted in host mode
    assert app.locator("#compareBtn").count() == 0
