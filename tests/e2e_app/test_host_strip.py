"""#689: a calm strip in a DAW (host mode only; the standalone page is unchanged).

The DAW owns the transport, the counters and the zoom, so the strip does not repeat them. The role models are Melodyne and Auto-Align 2 as ARA plugins.
These tests start the page in host mode the way the plugin shell does and count what the user sees: at most 8 controls in the top bar, one text with no
tracks, Hit / Time / Velocity for a selected hit, "snare · D2" in a row header, and two whole rows at 900 x 180. The standalone page keeps every control.
The plugin side has its own stage (plugins/ara/check.py, editor-strip). The screenshots go to $DRUMSPIKE_SHOT_DIR (default test-shots/)."""
import os

import pytest

from app_support import open_project, shot_dir
from test_host_firstopen import payload, row
from test_host_page import FOUR, analyzed, host_open

HIDDEN = ["#playBtn", "#stopBtn", "#followBtn", "#snapTgl", "#zoomSel", "#timeDisplay", "#sampleDisplay", "#brandIcon"]
HOST_ONLY_HIDDEN = [".zBtn[data-z=out]", ".zBtn[data-z=in]"]   # #745: hidden in both modes (the standalone has the Zoom select); zoom is in the menu and on keys
# the ids of the menu panel that make each hidden action reachable (the commands of static/keymap.js)
REACHABLE = {"#playBtn": "play_stop", "#stopBtn": "stop_return", "#followBtn": "follow_smooth", "#snapTgl": "snap", "#zoomSel": "zoom_full", ".zBtn[data-z=out]": "zoom_out", ".zBtn[data-z=in]": "zoom_in",
             "#timeDisplay": "counter_seconds", "#sampleDisplay": "counter_samples"}

CONTROLS = """() => { const vis = e => { const r = e.getBoundingClientRect(), cs = getComputedStyle(e);
    return r.width > 0 && r.height > 0 && cs.visibility !== 'hidden' && cs.display !== 'none'; };
  return [...document.querySelectorAll('#topbar button, #topbar select, #topbar input:not([type=hidden]), #topbar label')].filter(vis).map(e => e.id || e.className); }"""

# every element with text of the strip: the status bar, the info line, the lanes (the step chip is a button and not counted)
TEXTS = """() => { const out = [];
  const vis = e => { const r = e.getBoundingClientRect(), cs = getComputedStyle(e); return r.width > 1 && r.height > 1 && cs.visibility !== 'hidden' && cs.display !== 'none'; };
  for (const e of document.querySelectorAll('#statusbar *, #lanesScroll .empty-state, #lanesScroll .hostCard, #lanesScroll .hstCards')) {
    if (e.closest('#hostIntro, #progressWrap') || e.closest('.hidden')) continue;
    const own = [...e.childNodes].filter(n => n.nodeType === 3).map(n => n.textContent.trim()).join('');
    if (own && vis(e)) out.push((e.id || e.className || e.tagName) + ': ' + own);
  }
  return out; }"""


def shoot(page, name):
    if os.environ.get("DS_SHOT_PREFIX_689"):   # the "before" run of the ticket: the same shots with the page of main
        name = f"{os.environ['DS_SHOT_PREFIX_689']}-{name}"
    out = os.environ.get("DS_SHOT_DIR_689")
    path = (__import__("pathlib").Path(out) / name) if out else shot_dir(name)
    path.parent.mkdir(parents=True, exist_ok=True)
    page.screenshot(path=str(path))


def settle(page):
    page.wait_for_function("() => !FR.raf && FR.flags === 0")
    page.wait_for_timeout(300)


@pytest.fixture
def strip(host_app, make_project):
    host_app.set_viewport_size({"width": 900, "height": 180})
    analyzed(host_app, make_project(tracks=FOUR, seconds=6.0))
    settle(host_app)
    yield host_app
    host_app.set_viewport_size({"width": 1600, "height": 800})


def test_the_top_bar_shows_at_most_8_controls_in_host_mode(strip):
    got = strip.evaluate(CONTROLS)
    assert len(got) <= 8, got
    for sel in HIDDEN + HOST_ONLY_HIDDEN:
        assert strip.locator(sel).first.is_hidden(), f"{sel} is in the strip: {got}"
    assert strip.locator("#dirtyDot").is_hidden()
    # the Inspector toggle goes below the low-height limit; Analyze, Compare, Export and the menu stay (#745: zoom is in the menu and on keys)
    assert strip.locator("#inspectorBtn").is_hidden()
    for sel in ("#hostMenuBtn", "#analyzeAllBtn", "#compareBtn", "#exportAllBtn"):
        assert strip.locator(sel).is_visible(), sel


def test_every_hidden_action_stays_reachable_from_the_menu_or_a_key(strip):
    ids = strip.evaluate("() => DSHostMenu.model().flatMap(g => g.items.map(i => i.id))")
    for sel, cmd in REACHABLE.items():
        assert cmd in ids, f"{sel} has no menu item {cmd}"
    assert "inspector" in ids and "snap" in ids
    # a menu item runs the action: Snap flips the setting that the hidden checkbox showed, Follow takes the mode
    before = strip.evaluate("() => S.snap")
    strip.evaluate("() => DSShell.menu({ id: 'snap' })")
    assert strip.evaluate("() => S.snap") is (not before)
    strip.evaluate("() => DSShell.menu({ id: 'follow_page' })")
    assert strip.evaluate("() => S.followMode") == "page"
    # the keys: Space (play), F (follow), J (snap) are in the key table of the page
    keys = strip.evaluate("() => Object.fromEntries(DSKeys.COMMANDS.filter(c => ['play_stop', 'follow_toggle', 'snap'].includes(c.id)).map(c => [c.id, c.page_keys]))")
    assert "Space" in keys["play_stop"] and "J" in keys["snap"] and keys["follow_toggle"], keys


def test_the_standalone_page_keeps_the_same_controls(app, make_project):
    app.set_viewport_size({"width": 1600, "height": 800})
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    settle(app)
    for sel in HIDDEN:
        assert app.locator(sel).first.is_visible(), sel
    assert app.evaluate("() => document.body.classList.contains('host') || document.body.classList.contains('hostStrip')") is False
    assert app.locator("#ilFields").is_hidden() and app.locator("#stSel").text_content() == "no selection" and app.locator("#stSel").is_hidden()   # the texts of the standalone page are as before
    assert "(36)" in app.locator('.track[data-name="Kick In"] .tnote').inner_text()


def test_with_no_track_exactly_one_text_is_visible(host_app, make_project):
    host_app.set_viewport_size({"width": 900, "height": 180})
    host_open(host_app, make_project(tracks=(), seconds=6.0))
    text = "Add a clip to a Drum Spike track. In your DAW, the audio clip must be on a track that has the Drum Spike plugin."
    host_app.evaluate("() => { B.hostStates = async () => window.__answer || null; HST.init(); }")
    host_app.evaluate("p => HST.take(p)", payload([], "nocip", text))
    settle(host_app)
    got = host_app.evaluate(TEXTS)
    assert len(got) == 1 and got[0].endswith(": Add a clip to a Drum Spike track."), got   # #688: the first sentence; the rest is the tooltip
    assert "no selection" not in " ".join(got) and "No hit selected" not in " ".join(got)
    shoot(host_app, "strip-900x180-empty.png")
    host_app.set_viewport_size({"width": 1600, "height": 800})


def test_the_document_line_is_a_text_of_the_status_bar_and_the_row_texts_are_short(strip):
    rows = [row("q1", "Kick In", "analysing", "Kick In: analysing", [FOUR[0][0]]), row("q2", "Snare Top", "failed", "Snare Top: the analysis did not finish", [FOUR[1][0]], retry=True)]
    rows[1]["tip"] = "Snare Top: the analysis did not finish. Press Retry."
    strip.evaluate("() => { B.hostStates = async () => window.__answer || null; B.hostRetry = async ids => ({ ok: true, started: ids, refused: [] }); HST.init(); }")
    strip.evaluate("p => HST.take(p)", payload(rows, "analysing", "Analysing: 0 of 2 tracks."))
    settle(strip)
    assert strip.evaluate("() => document.getElementById('hstLine').parentNode.id") == "statusbar"   # not a row over the lanes
    line = strip.locator("#hstLine")
    assert line.is_visible() and "Analysing" in line.inner_text()
    assert strip.evaluate("() => document.getElementById('hstLine').getBoundingClientRect().top >= document.getElementById('statusbar').getBoundingClientRect().top - 1")
    # the long explanation of a track error is the tooltip of its strip
    tip = strip.evaluate("() => document.querySelector('.hostState[data-row=q2]').title")
    assert tip.endswith("Press Retry.") and len(tip) > 40
    shoot(strip, "strip-900x180-analysing.png")


def test_a_selected_hit_shows_hit_time_velocity_and_the_rest_is_the_tooltip(strip):
    assert strip.locator("#ilFields").is_hidden() and strip.locator("#stSel").is_hidden()
    strip.evaluate("() => { const n = S.order[0]; S.selTrack = n; S.sel = { track: n, index: 1 }; updateStatus(); }")
    settle(strip)
    assert strip.locator("#stSel").is_hidden(), "the Hit field says it; no second text for the same hit"
    assert strip.locator("#ilVel").evaluate("e => e.getBoundingClientRect().width") >= 24 and strip.input_value("#ilVel") != ""
    shown = strip.evaluate("() => [...document.querySelectorAll('#ilFields > .ilf')].filter(e => e.getBoundingClientRect().width > 0).map(e => e.querySelector('i').textContent)")
    assert shown == ["Hit", "Time", "Velocity"], shown
    tip = strip.evaluate("() => document.getElementById('infoLine').title")
    for word in ("Track:", "File sample:", "Origin:", "Offset:"):
        assert word in tip, tip
    shoot(strip, "strip-900x180-two-tracks-hit.png")


def test_the_row_header_says_role_and_note_name_and_the_tooltip_has_the_rest(strip):
    first = strip.locator('.track[data-name="Kick In"] .tnote')
    assert first.inner_text() == "kick · C1"
    snare = strip.locator('.track[data-name="Snare Top"] .tnote')
    assert snare.inner_text() == "snare · D1"
    assert "MIDI note 38" in snare.get_attribute("title")
    assert strip.evaluate("() => [...document.querySelectorAll('.hostCount')].every(e => getComputedStyle(e).display === 'none')")


def test_two_track_rows_are_whole_at_900_x_180(strip):
    geo = strip.evaluate("""() => { const b = e => { const r = e.getBoundingClientRect(); return { t: r.top, b: r.bottom }; };
      const lanes = b(document.querySelector('#lanesScroll'));
      const rows = [...document.querySelectorAll('.track')].filter(e => getComputedStyle(e).display !== 'none').map(b);
      return { lanes, rows, ih: innerHeight, vScroll: document.documentElement.scrollHeight - innerHeight }; }""")
    assert geo["ih"] == 180 and geo["vScroll"] <= 0, geo
    whole = [r for r in geo["rows"] if r["t"] >= geo["lanes"]["t"] - 1 and r["b"] <= geo["lanes"]["b"] + 1]
    assert len(whole) >= 2, geo
    assert strip.evaluate("() => document.body.classList.contains('hostStrip')")


def test_a_tall_window_keeps_the_inspector_and_the_overview(host_app, make_project):
    host_app.set_viewport_size({"width": 1600, "height": 900})
    analyzed(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("() => { setInspector(true, false); setOverview(true, false); }")
    settle(host_app)
    assert not host_app.evaluate("() => document.body.classList.contains('hostStrip') || document.body.classList.contains('hostLow')")
    assert host_app.locator("#inspectorBtn").is_visible() and host_app.locator("#inspector").is_visible() and host_app.locator("#overviewWrap").is_visible()
    assert len(host_app.evaluate(CONTROLS)) <= 8
    shoot(host_app, "strip-1600x900-tall.png")
