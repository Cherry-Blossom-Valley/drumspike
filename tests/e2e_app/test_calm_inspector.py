"""#699: a calm Inspector. A fresh track shows at most 8 rows (name, role, note, Sensitivity, Re-analyze, the loudness
histogram, the velocity range, the Learn buttons); everything rare sits in ONE fold "Advanced" (closed by default, its state
persists like the other section folds). The visible labels use plain words: a banned developer word in a label fails the
words check. The Sensitivity tooltip no longer says that the setting waits for a re-analyze (the hits follow the slider at
once). Each check is shown to fire on a planted bad case."""
import re

import pytest
from playwright.sync_api import expect

from app_support import open_project
from test_host_page import host_open
from test_host_song_time import NAMES, TRACKS

BANNED = ["detector", "refine window", "stage A", "bleed", "candidates", "one-shot"]
BANNED_RE = re.compile(r"detector|refine window|stage a\b|bleed|candidate|one-shot|one shot", re.I)
# every control that left the main rows and sits in the fold
IN_ADVANCED = [".pFollow", ".pDetector", ".pGap", ".pRefine", ".pRefineLo", ".pRefineHi", ".pVCut", ".pShift", ".lyChoose", ".lyRender",
               ".smCal", ".lnHist", ".lnAuto", "#insFile", "#insState", "#insDetected", "#insEdited", "#insMixBox"]
IN_MAIN = [".pSens", ".pVLo", ".pVHi", ".pNoteNum", ".bReanalyze", ".lnThis", ".lnNot", ".lnForget"]

# The name field is the header of the Inspector: with the Role row it is the "name/role" row of the ticket, so it is not counted twice.
ROWS = """() => [...document.querySelectorAll('#inspector .insRow:not(#insRoleSrcRow), #inspector .prow, #inspector .pactions')]
  .filter(e => e.getClientRects().length > 0 && getComputedStyle(e).visibility !== 'hidden')
  .map(e => (e.querySelector('label, .insLab, input, .pctl') || e).className + '|' + (e.querySelector('label, .insLab') || e).textContent.trim().slice(0, 24))"""


def banned_in(text):
    """The banned developer words found in a text of visible labels (the check of this file)."""
    return sorted({m.group(0).lower() for m in BANNED_RE.finditer(text)})


def fresh(page):
    page.evaluate("() => { localStorage.removeItem('dsg_ins_sec'); INSSEC.open = { ...INS_SEC_DEFAULT }; insSecApply(); }")


def pick(page, name):
    page.evaluate("n => { if (!S.inspector) setInspector(true, false); setSelTrack(n); syncInspector(true); }", name)
    page.wait_for_function("() => !FR.raf && FR.flags === 0")


@pytest.fixture
def plain(app, make_project):
    open_project(app, make_project(tracks=TRACKS, seconds=6.0))
    fresh(app)
    pick(app, NAMES[0])
    yield app


@pytest.fixture
def host(host_app, make_project):
    host_app.set_viewport_size({"width": 900, "height": 400})
    host_open(host_app, make_project(tracks=TRACKS, seconds=6.0))
    fresh(host_app)
    pick(host_app, NAMES[0])
    yield host_app
    host_app.set_viewport_size({"width": 1280, "height": 800})


def advanced(page):
    return page.locator('#inspector .insSec[data-sec="advanced"]')


@pytest.mark.parametrize("mode", ["plain", "host"])
def test_a_fresh_track_shows_at_most_eight_rows_and_the_fold_holds_the_rest(mode, request):
    page = request.getfixturevalue(mode)
    rows = page.evaluate(ROWS)
    assert 5 <= len(rows) <= 8, rows
    assert any("Sensitivity" in r for r in rows) and "Re-analyze" in page.inner_text("#inspector .pactions")
    assert page.evaluate("() => INSSEC.open.advanced") is False and advanced(page).locator(".insSecBody").is_hidden()
    assert page.locator('#inspector .insSec[data-sec="hits"]').count() == 0, "the Hits count section is gone"
    # the check fires: with the fold open the same count is higher than 8
    advanced(page).locator(".insSecHead").click()
    assert len(page.evaluate(ROWS)) > 8


@pytest.mark.parametrize("mode", ["plain", "host"])
def test_each_rare_control_sits_in_the_fold_and_each_common_one_does_not(mode, request):
    page = request.getfixturevalue(mode)
    for sel in IN_ADVANCED:
        sec = page.evaluate("s => { const e = document.querySelector('#inspector ' + s); return e && e.closest('.insSec') && e.closest('.insSec').dataset.sec; }", sel)
        assert sec == "advanced", (sel, sec)
    for sel in IN_MAIN:
        sec = page.evaluate("s => { const e = document.querySelector('#inspector ' + s); return e && e.closest('.insSec') && e.closest('.insSec').dataset.sec; }", sel)
        assert sec and sec != "advanced", (sel, sec)
    # the check fires: a control moved into the fold is found
    page.evaluate("() => document.querySelector('#inspector .insSec[data-sec=\"advanced\"] .insSecBody').appendChild(document.querySelector('#inspector .pSens').closest('.prow'))")
    assert page.evaluate("() => document.querySelector('#inspector .pSens').closest('.insSec').dataset.sec") == "advanced"


def test_the_fold_state_persists_and_the_default_is_closed(plain):
    head = advanced(plain).locator(".insSecHead")
    assert head.get_attribute("aria-expanded") == "false"
    head.click()
    assert head.get_attribute("aria-expanded") == "true"
    expect(plain.locator("#inspector .pGap")).to_be_visible()
    plain.reload()
    plain.wait_for_function("() => typeof S !== 'undefined' && S.loaded > 0")
    plain.evaluate("() => setInspector(true, false)")
    pick(plain, NAMES[0])
    assert advanced(plain).locator(".insSecHead").get_attribute("aria-expanded") == "true", "open after a reload"
    advanced(plain).locator(".insSecHead").click()
    plain.reload()
    plain.wait_for_function("() => typeof S !== 'undefined' && S.loaded > 0")
    plain.evaluate("() => setInspector(true, false)")
    pick(plain, NAMES[0])
    assert advanced(plain).locator(".insSecHead").get_attribute("aria-expanded") == "false", "closed after a reload"
    # the state is per fold, not per track
    advanced(plain).locator(".insSecHead").click()
    pick(plain, NAMES[1])
    assert advanced(plain).locator(".insSecHead").get_attribute("aria-expanded") == "true"
    fresh(plain)


@pytest.mark.parametrize("mode", ["plain", "host"])
def test_no_visible_label_has_a_developer_word(mode, request):
    page = request.getfixturevalue(mode)
    if page.evaluate("() => !INSSEC.open.advanced"):
        advanced(page).locator(".insSecHead").click()
    for name in (NAMES[0], NAMES[1]):   # a kick and a snare track (the snare shows Split flams)
        pick(page, name)
        text = page.evaluate("() => document.getElementById('inspector').textContent")
        assert banned_in(text) == [], banned_in(text)
        assert "Detection method" in text and "Snap to attack" in text and "Shift all hits" in text
    # the check fires on each banned word, as a label and as a button
    for word in BANNED:
        assert banned_in(f"Settings {word} here"), word
        page.evaluate("w => { const l = document.createElement('label'); l.id = 'planted'; l.textContent = 'Planted ' + w; document.querySelector('#inspector .pbody').appendChild(l); }", word)
        assert banned_in(page.evaluate("() => document.getElementById('inspector').textContent")), word
        page.evaluate("() => document.getElementById('planted').remove()")
    assert banned_in("Sensitivity, Velocity range, Note, Learn This, Re-analyze, Detection method") == []


def test_the_sensitivity_tooltip_does_not_wait_for_a_reanalyze(plain):
    tips = plain.evaluate("""() => { const l = [...document.querySelectorAll('#inspector .hgHead .pinfo')].map(e => e.title), s = document.querySelector('#inspector .pSens').title,
      w = document.querySelector('#inspector .hgSensWrap').title; return { info: l, slider: s, wrap: w }; }""")
    assert tips["info"] and "Higher" in tips["info"][0], tips
    for t in tips["info"] + [tips["slider"], tips["wrap"]]:
        assert "re-analyze" not in t.lower(), t
    # the check fires: the old sentence is found
    assert "re-analyze" in "Applies on the next re-analyze.".lower()
    # the live re-pick is the reason: the slider changes the hits without a Re-analyze
    head = plain.locator('#inspector .insSec[data-sec="detection"] .insSecHead').get_attribute("title")
    assert head.startswith("Sensitivity applies at once"), head


def test_the_hit_counts_and_the_file_rows_are_in_the_fold(plain):
    advanced(plain).locator(".insSecHead").click()
    expect(plain.locator("#insHitsRow")).to_be_visible()
    expect(plain.locator("#insDetected")).to_have_text("3")
    expect(plain.locator("#insFileRow")).to_be_visible()
    assert plain.evaluate("() => document.querySelector('#insHitsRow').closest('.insSec').dataset.sec") == "advanced"
    # a select of another track keeps the rows (the panel is rebuilt, the rows come back)
    pick(plain, NAMES[1])
    assert plain.evaluate("() => document.querySelector('#insFileRow').closest('.insSec').dataset.sec") == "advanced"
    # with no track the rows are in the hidden home, not lost
    plain.evaluate("() => { S.selTrack = null; syncInspector(true); }")
    assert plain.evaluate("() => document.querySelector('#insFileRow').parentNode.id") == "insAdvHome"
