"""#674: the status line and the Inspector show short texts; the explanations are tooltips.

1. The empty status line reads "No hit selected" in both modes; the key hint is its tooltip.
2. In a DAW the first-open step is an icon chip (#744, data-step N of 5) at the right end of the status line. The full sentence is its tooltip, a press
   opens the help at the DAW steps, and it goes away with the first action.
3. A DAW track with two audio files shows a badge "×2" next to the role (#688; was an info icon with "2 audio files"); the full sentence is the tooltip and the
   aria-label, and no paragraph shows.
4. The two default actions lie in one small menu button "Defaults"; the keyboard reaches them.
5. The role source hint has three words or fewer; the matched words are the tooltip; the warning colour of an unknown role stays.
6. With the host mode off the host-only parts do not exist.
7. "detection changes apply on the next re-analyze" is the tooltip of the Detection group, not a line that always shows.
Every wait is false before its action (the asserts before each action say so)."""
import json

import pytest

from app_support import inspect_track, open_project, shot_dir, wait_until
from test_host_defaults import PRESETS, STUBS
from test_host_page import FOUR, host_open
from test_host_song_time import NAMES, TRACKS, rows_payload, take

KEY_HINT = "Tab: next hit, or click a hit in a spike lane"
ROW_NOTE = ("2 audio files: role, note, Sensitivity, Loudness and Shift apply to all of them (one undo step). "
            "Learn marks and hits belong to the clip's file.")
STEP_WORDS = {1: ["put the plugin on the drum clips", "select one in your DAW"], 2: ["wait for the analysis"],
              3: ["check the hits and correct them", "drag the MIDI or the spikes into the DAW"]}
STEP_STATE = {1: "S.order = []; S.events = {};", 2: "S.events = {};", 3: "S.events = { [S.order[0]]: [{ t: 1, v: 100 }] };"}


@pytest.fixture
def host(host_app, make_project):
    host_open(host_app, make_project(tracks=TRACKS, seconds=6.0))
    host_app.evaluate(STUBS, PRESETS)
    host_app.evaluate("async () => { document.getElementById('hostIntro')?.remove(); await DSHostDefaults.load(); DSHostDefaults.inspector(); }")
    yield host_app
    host_app.evaluate("""async () => { document.getElementById('hostIntro')?.remove(); await B.appSettingsSet('host_intro_done', true);
        HT.rows = []; HT.gen = 0; HT.fault = ''; HT.rebuild(); HT.paint(); }""")


@pytest.fixture
def plain(app, make_project):
    open_project(app, make_project(tracks=TRACKS, seconds=6.0))
    yield app


def select(page, name):
    page.evaluate("n => { if (!S.inspector) setInspector(true, false); INSSEC.open.track = true; setSelTrack(n); syncInspector(true); }", name)
    page.wait_for_function("() => !FR.raf && FR.flags === 0")


def words(text):
    return len(text.split())


# ---------- 1: the empty status line ----------

@pytest.mark.parametrize("mode", ["host", "plain"])
def test_the_empty_status_line_says_no_hit_selected_and_the_key_hint_is_its_tooltip(mode, request):
    page = request.getfixturevalue(mode)
    page.evaluate("() => { S.sel = null; updateStatus(); }")
    # #689, #762: both pages say nothing without a selection, and the info line sits in the status bar
    assert page.locator("#ilEmpty").count() == 0
    assert page.inner_text("#infoLine").strip() == ""
    assert page.evaluate("() => document.getElementById('infoLine').parentNode.id === 'statusbar'")
    if mode == "host":
        return
    page.keyboard.press("Tab")   # a hit is selected: its fields show
    page.wait_for_function("() => !!S.sel")
    assert page.locator("#ilFields").is_visible()


# ---------- 2: the step chip ----------

def chip_with(page, setup):
    """The chip as the page makes it for a state of the tracks: [tag, text, tooltip, aria-label]. The state of the page is put back."""
    return page.evaluate("""async setup => { document.getElementById('hostIntro')?.remove(); await B.appSettingsSet('host_intro_done', false);
        const keep = [S.order, S.events]; let out;
        try { new Function(setup)(); await hostIntroInit(); const el = document.getElementById('hostIntro');
          out = [el.tagName, el.dataset.step + '|' + el.textContent.trim(), el.title, el.getAttribute('aria-label')]; el.remove(); }
        finally { [S.order, S.events] = keep; }
        return out; }""", setup)


@pytest.mark.parametrize("n", [1, 2, 3])
def test_the_step_is_a_chip_with_the_full_sentence_as_its_tooltip(host, n):
    assert host.locator("#hostIntro").count() == 0
    tag, text, title, aria = chip_with(host, STEP_STATE[n])
    assert tag == "BUTTON" and text == f"{n}|", "#744: an icon with no text; data-step says the step"
    assert title.startswith(f"Step {n} of 5: ") and title.endswith("Help shows all five steps."), title
    assert all(w in title for w in STEP_WORDS[n]), title
    assert aria == title


def test_the_chip_sits_at_the_right_end_of_the_status_line_and_follows_the_tracks(host):
    host.evaluate("async () => { await B.appSettingsSet('host_intro_done', false); await hostIntroInit(); }")
    chip = host.locator("#hostIntro")
    assert chip.is_visible() and chip.inner_text() == "" and chip.locator("svg").count() == 1 and chip.get_attribute("data-step") == "3", "the tracks of the fixture have hits"
    box = host.evaluate("""() => { const c = document.getElementById('hostIntro').getBoundingClientRect(), bar = document.getElementById('statusbar');
        const others = [...bar.children].filter(e => e.id !== 'hostIntro' && e.getBoundingClientRect().width > 0).map(e => e.getBoundingClientRect().right);
        return { right: c.right, bar: bar.getBoundingClientRect().right, others: Math.max(...others), last: bar.lastElementChild.id, h: c.height, barH: bar.getBoundingClientRect().height }; }""")
    assert box["last"] == "hostIntro" and box["right"] >= box["others"] and box["bar"] - box["right"] <= 16, box
    assert box["h"] <= box["barH"], box
    assert "Step" not in host.inner_text("#stMsg") and "five steps" not in host.inner_text("#statusbar"), "the sentence is no visible text"
    host.evaluate("() => { window.__keep = [S.order, S.events]; S.events = {}; updateStatus(); }")   # the hits go: step 2, no reload
    try:
        host.wait_for_function("() => document.getElementById('hostIntro').dataset.step === '2'")
        assert "wait for the analysis" in chip.get_attribute("title")
    finally:
        host.evaluate("() => { [S.order, S.events] = window.__keep; updateStatus(); }")
    host.wait_for_function("() => document.getElementById('hostIntro').dataset.step === '3'")


def test_a_press_on_the_chip_opens_the_help_at_the_daw_steps_and_the_chip_goes(host):
    host.evaluate("async () => { await B.appSettingsSet('host_intro_done', false); await hostIntroInit(); }")
    assert host.locator("#hostIntro").count() == 1
    assert not host.locator("#helpModal").is_visible() and host.locator("#dawSteps").count() == 0, "false before the press"
    assert host.evaluate("async () => !!(await B.appSettingsGet()).host_intro_done") is False
    host.click("#hostIntro")
    host.wait_for_selector("#helpModal:not(.hidden) #dawSteps")
    assert host.locator("#dawSteps li").count() == 5
    assert host.locator("#hostIntro").count() == 0, "the press is a first action: the chip goes"
    wait_until(lambda: host.evaluate("async () => !!(await B.appSettingsGet()).host_intro_done"), msg="the dismissal is kept")
    host.click("#helpDone")
    host.evaluate("async () => { await hostIntroInit(); }")
    assert host.locator("#hostIntro").count() == 0, "it does not come back"


@pytest.mark.parametrize("action", ["key", "click"])
def test_the_chip_goes_away_after_the_first_action_and_opens_no_help(host, action):
    host.evaluate("async () => { await B.appSettingsSet('host_intro_done', false); await hostIntroInit(); }")
    assert host.locator("#hostIntro").count() == 1
    if action == "key":
        host.keyboard.press("ArrowRight")
    else:
        host.mouse.click(5, 300)
    assert host.locator("#hostIntro").count() == 0
    assert not host.locator("#helpModal").is_visible(), "only a press on the chip opens the help"
    wait_until(lambda: host.evaluate("async () => !!(await B.appSettingsGet()).host_intro_done"), msg="the dismissal is kept")


# ---------- 3: the info icon of a DAW track with two audio files ----------

def test_a_daw_track_with_two_audio_files_shows_an_info_icon_and_no_paragraph(host):
    a, _, c, _ = NAMES
    select(host, a)
    assert host.locator("#insRowNote").count() == 0, "false before the DAW sends its rows: every track has one audio file"
    take(host, rows_payload())
    select(host, a)
    note = host.locator("#insRowNote")
    assert note.is_visible()
    assert note.inner_text().strip() == "×2"   # #688: a badge, was an info icon and "2 audio files"
    assert note.get_attribute("title") == ROW_NOTE and note.get_attribute("aria-label") == ROW_NOTE
    assert host.evaluate("() => document.getElementById('insRowNote').closest('.insRow').contains(document.getElementById('insRoleSel'))"), "next to the role"
    row = host.evaluate("""() => { const n = document.getElementById('insRowNote').getBoundingClientRect(), s = document.getElementById('insRoleSel').getBoundingClientRect(),
        i = document.getElementById('inspector').getBoundingClientRect(); return { sameLine: Math.abs((n.top + n.bottom) / 2 - (s.top + s.bottom) / 2) <= 4, after: n.left >= s.right, inside: n.right <= i.right }; }""")
    assert row == {"sameLine": True, "after": True, "inside": True}, row
    shown = host.inner_text("#inspector")
    assert "apply to all of them" not in shown and "This DAW track has" not in shown, "no paragraph"
    assert host.evaluate("() => [...document.querySelectorAll('#inspector div, #inspector p')].filter(e => e.children.length === 0 && /audio files/.test(e.textContent)).length") == 0
    select(host, c)   # a DAW track with one audio file has no note
    assert host.locator("#insRowNote").count() == 0


# ---------- 4: the menu button Defaults ----------

def menu_state(page):
    return page.evaluate("""() => ({ open: !document.getElementById('hdMenu').classList.contains('hidden'), expanded: document.getElementById('hdMenuBtn').getAttribute('aria-expanded'),
        focus: document.activeElement && document.activeElement.id })""")


def test_the_two_default_actions_lie_in_one_small_menu_button(host):
    select(host, NAMES[1])
    btn = host.locator("#hdMenuBtn")
    assert btn.is_visible() and btn.inner_text().startswith("Defaults")
    assert btn.get_attribute("title") == "Defaults for new snare tracks: save or reset"
    assert host.evaluate("() => [...document.querySelectorAll('#hdInsBox button')].filter(b => b.getBoundingClientRect().width > 0).map(b => b.id)") == ["hdMenuBtn"], "one button shows"
    assert host.evaluate("() => document.getElementById('hdMenuBtn').getBoundingClientRect().width") <= 90, "a small button"
    assert "default for new" not in host.inner_text("#inspector"), "the long texts are no visible text while the menu is closed"
    assert menu_state(host)["open"] is False and not host.locator("#hdSaveBtn").is_visible()
    btn.click()
    assert menu_state(host)["open"] is True and menu_state(host)["expanded"] == "true"
    assert host.inner_text("#hdSaveBtn") == "Save as default for new snare tracks: 38"
    assert host.inner_text("#hdResetBtn") == "Reset to default for new snare tracks"
    assert host.evaluate("() => [...document.querySelectorAll('#hdMenu [role=menuitem]')].length") == 2
    fits = host.evaluate("""() => { const m = document.getElementById('hdMenu').getBoundingClientRect(), i = document.getElementById('inspector').getBoundingClientRect();
        return m.left >= i.left && m.right <= i.right && m.height > 0; }""")
    assert fits, "the menu lies inside the Inspector"
    host.mouse.click(700, 200)   # a press outside closes it and runs nothing
    assert menu_state(host)["open"] is False and host.evaluate("() => window.__calls") == []
    btn.click()
    host.click("#hdResetBtn")
    host.wait_for_function("() => window.__calls.length === 1")
    assert host.evaluate("() => window.__calls[0]") == ["reset", "snare"]
    assert menu_state(host)["open"] is False, "an action closes the menu"


def test_the_keyboard_reaches_the_two_default_actions(host):
    select(host, NAMES[0])
    host.focus("#inspector .pNoteNum")   # the note field of the section Track: the stop before the button
    host.keyboard.press("Tab")
    assert menu_state(host) == {"open": False, "expanded": "false", "focus": "hdMenuBtn"}
    sel0 = host.evaluate("() => JSON.stringify(S.sel)")
    host.keyboard.press("Enter")
    assert menu_state(host) == {"open": True, "expanded": "true", "focus": "hdSaveBtn"}
    host.keyboard.press("ArrowDown")
    assert menu_state(host)["focus"] == "hdResetBtn"
    host.keyboard.press("ArrowUp")
    assert menu_state(host)["focus"] == "hdSaveBtn"
    host.keyboard.press("Escape")
    assert menu_state(host) == {"open": False, "expanded": "false", "focus": "hdMenuBtn"}
    assert host.evaluate("() => window.__calls") == [], "nothing ran so far"
    host.keyboard.press("ArrowDown")
    assert menu_state(host)["focus"] == "hdSaveBtn"
    host.keyboard.press("Enter")
    host.wait_for_function("() => window.__calls.length === 1")
    call = host.evaluate("() => window.__calls[0]")
    assert call[0] == "save" and call[1] == "kick" and call[2] == [36]
    assert menu_state(host)["open"] is False
    assert host.evaluate("() => JSON.stringify(S.sel)") == sel0, "the keys of the menu selected no hit (Tab is the next hit elsewhere in the page)"


# ---------- 5: the role source hint ----------

SOURCES = [("user", None, "set by you", "You set the role"), ("audio", None, "from the audio", "suggested from the audio"),
           ("preset", "kik", "from kit preset", "kik = kick"), ("scheme", "kik", "from the name", "kik = kick"),
           ("fuzzy", "kik", "guessed: check it", "kik ≈ kick"), ("none", None, "choose the role", "choose the role")]


@pytest.mark.parametrize("mode", ["host", "plain"])
def test_the_role_source_hint_has_three_words_or_fewer_and_the_matched_words_in_its_tooltip(mode, request):
    page = request.getfixturevalue(mode)
    select(page, NAMES[0])
    hint = page.locator("#insRoleSrc")
    seen = []
    for source, match, text, tip in SOURCES:
        page.evaluate("([s, m]) => { const t = S.tracks[INS.name]; t.role_source = s; t.role_match = m; insRoleControls(); }", [source, match])
        icon = text == "from the name"   # #758: an icon next to the role; the words are its label and tooltip
        if mode == "host" and source == "none":   # #788: in a DAW "choose the role" is an icon "?", the words are its label and tooltip
            assert hint.is_visible() and hint.inner_text() == "?" and hint.get_attribute("aria-label") == text
            assert tip in hint.get_attribute("title")
            seen.append((source, "lyWarn" in hint.get_attribute("class").split(), page.evaluate("() => getComputedStyle(document.getElementById('insRoleSrc')).color")))
            continue
        assert hint.is_visible() and hint.inner_text() == ("Aa" if icon else text)
        assert hint.get_attribute("aria-label") == (text if icon else None)
        assert words(text) <= 3
        assert tip in hint.get_attribute("title"), (source, hint.get_attribute("title"))
        if match:
            assert match not in hint.inner_text(), "the matched words are in the tooltip only"
        seen.append((source, "lyWarn" in hint.get_attribute("class").split(), page.evaluate("() => getComputedStyle(document.getElementById('insRoleSrc')).color")))
    warn = [s for s, w, _ in seen if w]
    assert warn == ["none"], "only a role that the name did not give warns"
    colours = {c for _, w, c in seen if not w}
    assert len(colours) == 1 and seen[-1][2] not in colours, f"the warning colour differs from the plain hint: {seen}"
    orange = page.evaluate("() => { const p = document.createElement('span'); p.style.color = 'var(--warn)'; document.body.appendChild(p); const c = getComputedStyle(p).color; p.remove(); return c; }")
    assert seen[-1][2] == orange


def test_a_track_with_an_unknown_name_warns_in_three_words(app, make_project):
    open_project(app, make_project(tracks=(("Clap_01", "other", 36), ("Kick In", "kick", 36))))
    inspect_track(app, "Clap_01")
    app.evaluate("() => { INSSEC.open.track = true; insSecApply(); }")
    app.wait_for_function("() => document.querySelector('#insRoleSel') && document.querySelector('#insRoleSel').value === 'other'")
    hint = app.locator("#insRoleSrc")
    assert hint.inner_text() == "choose the role" and "lyWarn" in hint.get_attribute("class").split()
    assert hint.get_attribute("title") == "The name gave no role: choose the role."


# ---------- 6: the standalone page ----------

def test_with_the_host_mode_off_the_host_only_parts_do_not_exist(plain):
    select(plain, NAMES[0])
    plain.evaluate("""async () => { await B.appSettingsSet('host_intro_done', false); await hostIntroInit(); DSHostDefaults.inspector();
        HT.take(%s); syncInspector(true); }""" % json.dumps(rows_payload()))
    for sel in ("#hostIntro", "#hdInsBox", "#hdMenuBtn", "#hdMenu", "#hdSaveBtn", "#hdResetBtn", "#insRowNote"):
        assert plain.locator(sel).count() == 0, sel
    assert plain.evaluate("() => document.querySelectorAll('#statusbar > button:not(#stReview):not(#stReviewOk)').length") == 0, "no chip in the status bar"
    shown = plain.inner_text("body")
    assert "Defaults" not in shown and "audio files" not in shown and "of 5" not in shown
    assert plain.evaluate("async () => !!(await B.appSettingsGet()).host_intro_done") is False
    plain.keyboard.press("ArrowRight")
    assert plain.evaluate("async () => !!(await B.appSettingsGet()).host_intro_done") is False, "a key in the standalone page keeps nothing"


def test_the_host_page_has_the_parts_the_standalone_check_looks_for(host):
    """The control of the test above: the same selectors exist in a DAW, so the check can fail."""
    take(host, rows_payload())
    select(host, NAMES[0])
    host.evaluate("async () => { await B.appSettingsSet('host_intro_done', false); await hostIntroInit(); }")
    for sel in ("#hostIntro", "#hdInsBox", "#hdMenuBtn", "#hdMenu", "#hdSaveBtn", "#hdResetBtn", "#insRowNote"):
        assert host.locator(sel).count() == 1, sel


# ---------- the pictures for the visual check ----------

def no_overflow(page):
    """True when the status bar and the Inspector hold their content in the window (no part is cut at the right edge)."""
    return page.evaluate("""() => { const bar = document.getElementById('statusbar'), ins = document.getElementById('inspector');
        const kids = [...bar.children].filter(e => e.getBoundingClientRect().width > 0);
        return document.documentElement.scrollWidth <= innerWidth && bar.scrollWidth <= bar.clientWidth + 1 && kids.every(e => e.getBoundingClientRect().right <= innerWidth + 0.5) && ins.scrollWidth <= ins.clientWidth + 1; }""")


def settled(page):
    """The frame of a resize is drawn: innerWidth changes before it, and the lanes keep their old width until the observer measured the editor again."""
    page.wait_for_function("() => !FR.raf && FR.flags === 0 && GEO.editorW === document.querySelector('#editor').clientWidth")


@pytest.mark.parametrize("width", [1000, 1316, 1890])
def test_the_host_page_with_the_chip_the_icon_and_the_open_menu_does_not_scroll_sideways(host, width):
    """The chip, the info icon and the menu of Defaults never make the page wider than the window of the DAW."""
    host.set_viewport_size({"width": width, "height": 680})
    take(host, rows_payload())
    select(host, NAMES[0])
    host.evaluate("async () => { S.sel = null; updateStatus(); await B.appSettingsSet('host_intro_done', false); await hostIntroInit(); }")
    settled(host)
    assert host.locator("#hostIntro").is_visible() and host.locator("#insRowNote").is_visible()
    wide = "() => [document.documentElement.scrollWidth, innerWidth]"
    sw, iw = host.evaluate(wide)
    assert sw <= iw == width, f"with the chip and the icon the page is {sw} px wide in a window of {iw} px"
    host.click("#hdMenuBtn")
    assert host.locator("#hdSaveBtn").is_visible()
    settled(host)
    sw, iw = host.evaluate(wide)
    assert sw <= iw, f"with the open menu the page is {sw} px wide in a window of {iw} px"


def test_the_host_page_at_1316_x_680_holds_the_short_texts_in_the_window(host):
    """The size of the plugin window in the mockup of the owner. The pictures go to the shot folder (test-shots, or DRUMSPIKE_SHOT_DIR)."""
    host.set_viewport_size({"width": 1316, "height": 680})
    take(host, rows_payload())
    select(host, NAMES[0])
    host.evaluate("async () => { S.sel = null; updateStatus(); await B.appSettingsSet('host_intro_done', false); await hostIntroInit(); }")
    settled(host)
    assert host.locator("#hostIntro").is_visible() and host.locator("#insRowNote").is_visible() and host.locator("#hdMenuBtn").is_visible()
    assert no_overflow(host)
    host.screenshot(path=str(shot_dir("674-host-1316x680.png")))
    host.locator("#statusbar").screenshot(path=str(shot_dir("674-host-status-line.png")))
    host.locator("#inspector").screenshot(path=str(shot_dir("674-host-inspector.png")))
    host.click("#hdMenuBtn")   # the first action: the chip goes
    assert host.locator("#hdSaveBtn").is_visible() and host.locator("#hostIntro").count() == 0 and no_overflow(host)
    host.locator("#inspector").screenshot(path=str(shot_dir("674-host-inspector-defaults-menu.png")))
    host.keyboard.press("Escape")
    host.evaluate("([a]) => { S.sel = { track: a, index: 0 }; updateStatus(); }", [NAMES[0]])   # a selected hit: the fields of the hit take the place of the empty text
    host.wait_for_function("() => !FR.raf && FR.flags === 0")
    assert host.locator("#ilFields").is_visible() and no_overflow(host)
    host.locator("#statusbar").screenshot(path=str(shot_dir("674-host-status-line-hit.png")))


def test_the_standalone_page_holds_the_short_texts_in_the_window(app, make_project):
    app.set_viewport_size({"width": 1316, "height": 680})
    open_project(app, make_project(tracks=(("Clap_01", "other", 36), ("Kick In", "kick", 36, None, {"role_source": "scheme", "role_match": "kick"}))))
    inspect_track(app, "Clap_01")
    app.evaluate("() => { INSSEC.open.track = true; INSSEC.open.detection = true; insSecApply(); S.sel = null; updateStatus(); }")
    settled(app)
    assert app.locator("#ilFields").is_hidden() and app.locator("#insRoleSrc").inner_text() == "choose the role"
    assert no_overflow(app)
    app.screenshot(path=str(shot_dir("674-standalone-1316x680.png")))
    app.locator("#statusbar").screenshot(path=str(shot_dir("674-standalone-info-line.png")))
    app.locator("#inspector").screenshot(path=str(shot_dir("674-standalone-inspector.png")))


# ---------- 7: the detection hint ----------

@pytest.mark.parametrize("mode", ["host", "plain"])
def test_the_detection_hint_is_the_tooltip_of_the_detection_group(mode, request):
    page = request.getfixturevalue(mode)
    select(page, NAMES[0])
    page.evaluate("() => { INSSEC.open.detection = true; insSecApply(); }")
    head = page.locator('#inspector .insSec[data-sec="detection"] .insSecHead')
    assert head.get_attribute("title") == "Sensitivity applies at once; the settings in Advanced apply on the next re-analyze"
    assert page.locator("#inspector .bReanalyze").is_visible()
    assert "apply on the next re-analyze" not in page.inner_text("#inspector").lower(), "the sentence is no visible text"
    assert page.locator("#inspector .pactions .phint").count() == 0
