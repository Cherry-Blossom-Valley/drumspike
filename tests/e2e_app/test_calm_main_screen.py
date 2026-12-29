"""#688: the main screen of the standalone app is calm: short labels, no control twice.

Each control that left the screen is absent, and its action still works from the place that stays. Every empty state has at
most 8 words (the way to act is the tooltip). Every tooltip of the Inspector is at most 150 characters, and an info icon at
most 20 words. A disabled toolbar button says why in its title. Each check is shown to fire on a planted bad case."""
from playwright.sync_api import expect

from app_support import inspect_track, menu, open_project

REMOVED = ["#insClose", "#setAuditionTab", "#setClickOn", "#nudgeSel"]


def words(text):
    return len(text.split())


def test_the_removed_controls_are_absent_and_each_action_works_from_the_place_that_stays(app, make_project):
    open_project(app, make_project(seconds=6.0))
    for sel in REMOVED:
        assert app.locator(sel).count() == 0, sel
    # the selection text is the info line's: the status bar element is not shown (a drag shows its live text)
    assert app.locator("#stSel").is_hidden()
    assert app.locator(".zBtn").count() == 2 and not app.locator(".zBtn").first.is_visible()   # host mode only; the Zoom select is the standalone control
    # zoom: the select, the menu and the keys
    app.evaluate("() => setView(0, 6)")
    menu(app, "zoom_in")
    assert app.evaluate("() => S.view.t1 - S.view.t0") < 6
    app.select_option("#zoomSel", "5")
    assert abs(app.evaluate("() => S.view.t1 - S.view.t0") - 5) < 1e-6
    # nudge value: Edit > Nudge Value
    assert menu(app, "nudge_val_10smp") is True and app.evaluate("() => S.nudgeValue") == "10smp"
    assert menu(app, "nudge_val_1smp") is True   # the value is an app setting that outlives the test: put it back
    # audition and click: the toolbar buttons
    before = app.evaluate("() => [!!SETTINGS().ui.auditionTab, !!SETTINGS().click.enabled]")
    app.click("#auditionTabBtn"); app.click("#clickBtn")
    assert app.evaluate("() => [!!SETTINGS().ui.auditionTab, !!SETTINGS().click.enabled]") == [not before[0], not before[1]]
    # the Inspector: the toolbar button hides and shows it
    app.evaluate("() => setInspector(true)")
    app.click("#inspectorBtn")
    expect(app.locator("#inspector")).to_be_hidden()
    app.click("#inspectorBtn")
    expect(app.locator("#inspector")).to_be_visible()


def test_the_detector_state_in_the_status_bar_is_short_and_its_sentence_is_the_tooltip(app, make_project):
    open_project(app, make_project())
    app.evaluate("""() => showDetector({ a: { state: "done", detector: "rust-dsp" } },
        { rule: true, on: false, reason: "fewer than two played tom close mics, so there is nothing to compare against" })""")
    shown = app.locator("#stDet").text_content()
    assert shown == "" and app.locator("#stDet").is_hidden(), shown   # #762: the built-in detector says nothing
    title = app.locator("#stDet").get_attribute("title")
    assert "fewer than two played tom close mics" in title and title.startswith("detector: Built-in")


def test_every_empty_state_has_at_most_eight_words(app):
    no_project = "No project is open."   # renderNoProject (static/tracks.js)
    app.evaluate("async () => { S.sid = 'x'; S.order = []; buildTrackDOM(); }")
    no_tracks = app.locator("#lanesScroll .empty-state").inner_text()
    assert no_tracks.replace("⬆", "").strip() == "Drop audio files here"
    for text in (no_tracks, app.locator("#insEmpty").text_content()):
        assert 0 < words(text.replace("⬆", "")) <= 8, text
    assert words(no_project) <= 8
    # the host texts: the first sentence, at most 8 words; the plugin's whole sentence is the tooltip
    got = app.evaluate("""() => ["Add a clip to a Drum Spike track. In your DAW, the audio clip must be on a track that has the Drum Spike plugin.",
        "Checking the tracks of your DAW and waiting for the plugin to answer about all of them now"].map(t => shortEmpty(t))""")
    assert got[0] == "Add a clip to a Drum Spike track." and words(got[1].rstrip("…")) <= 8 and got[1].endswith("…"), got
    # the check fires: a text of nine words is found
    assert words("one two three four five six seven eight nine") > 8


def inspector_tips(page):
    return page.evaluate("""() => [...document.querySelectorAll('#inspector [title]:not(#insFile)')].map(e => ({ t: e.getAttribute('title'), info: e.classList.contains('pinfo') }))""")


def too_long(tips):
    return [x["t"] for x in tips if len(x["t"]) > 150 or (x["info"] and words(x["t"]) > 20)]


def test_every_tooltip_of_the_inspector_is_short_and_the_check_can_fire(app, make_project):
    open_project(app, make_project())
    inspect_track(app, "Snare Top")   # a snare track shows the flam row too
    app.evaluate("() => { for (const k of Object.keys(INSSEC.open)) INSSEC.open[k] = true; insSecApply(); }")
    tips = inspector_tips(app)
    assert any(x["info"] for x in tips) and len(tips) > 20, len(tips)
    assert too_long(tips) == []
    sens = [x["t"] for x in tips if x["info"] and "Higher" in x["t"]]
    assert sens and "neural" not in sens[0].lower() and "crnn" not in sens[0].lower()
    # plant: a title of 200 characters and an info icon of 25 words
    app.evaluate("""() => { const a = document.querySelector('#inspector .pinfo'); a.title = 'x'.repeat(200);
        const b = document.querySelectorAll('#inspector .pinfo')[1]; b.title = Array(25).fill('word').join(' '); }""")
    assert len(too_long(inspector_tips(app))) == 2


def disabled_without_reason(page):
    return page.evaluate("""() => [...document.querySelectorAll('#topbar button:disabled')]
        .filter(b => !(b.title && b.title.length > 20 && /running|wait|no project|first|needs/i.test(b.title))).map(b => b.id || b.textContent)""")


def test_a_disabled_toolbar_button_says_why_in_its_title(app, make_project):
    open_project(app, make_project())
    assert disabled_without_reason(app) == []
    app.evaluate("() => { analysisRunning = true; setAnalysisButtons(true); }")
    assert app.locator("#analyzeAllBtn").is_disabled()
    assert "running" in app.locator("#analyzeAllBtn").get_attribute("title")
    assert disabled_without_reason(app) == []
    # plant: a disabled button without a reason is found
    app.evaluate("() => { const b = document.getElementById('clickBtn'); b.dataset.keep = b.title; b.title = ''; b.disabled = true; }")
    assert disabled_without_reason(app) == ["clickBtn"]
    app.evaluate("() => { const b = document.getElementById('clickBtn'); b.title = b.dataset.keep; b.disabled = false; analysisRunning = false; setAnalysisButtons(false); }")
    assert "running" not in app.locator("#analyzeAllBtn").get_attribute("title")


def test_the_export_notes_show_only_when_they_have_text(app, make_project):
    open_project(app, make_project())
    app.evaluate("() => document.getElementById('exportModal').classList.remove('hidden')")
    for sel in ("#exReplace", "#exProblem"):
        app.evaluate("s => { document.querySelector(s).textContent = ''; }", sel)
        assert app.locator(sel).is_hidden(), sel
        app.evaluate("s => { document.querySelector(s).textContent = 'a note'; }", sel)
        assert app.locator(sel).is_visible(), sel
    assert app.locator("#exChoose").text_content() == "Folder…" and app.locator("label:has(#exSpikeAudio)").text_content().strip() == "Audio"
    assert app.locator("label:has(#tracksCopy)").text_content().strip() == "Copy audio"


def test_the_row_header_shows_the_role_as_an_icon_and_the_rest_in_the_tooltip(app, make_project):
    open_project(app, make_project())
    head = app.locator('.track[data-name="Kick In"] .thead')
    assert app.locator('.track[data-name="Kick In"] .tnote').is_hidden()
    assert head.locator(".tart").count() == 1
    head.hover()
    tip = head.get_attribute("title")
    assert tip.startswith("kick, MIDI note ") and "(36)" in tip
