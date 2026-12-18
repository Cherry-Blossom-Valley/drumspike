"""#760 (audit 8 and 9): the standalone toolbar is one SVG icon set (no emoji, no arrow glyph, no
text button), and Settings has four categories whose rows carry no visible hint that repeats a
tooltip or a select."""
from playwright.sync_api import expect

from app_support import menu, settings_cat

ICON_BUTTONS = ["#addTracksBtn", "#exportAllBtn", "#snapTgl", "#followBtn", "#clickBtn", "#feedbackBtn"]


def test_every_toolbar_icon_is_an_svg_with_a_name_and_no_glyph_text(app):
    for sel in ICON_BUTTONS:
        el = app.locator(sel)
        assert el.locator("svg").count() == 1, sel
        assert el.text_content().strip() == "", (sel, el.text_content())
        label = app.evaluate("s => document.querySelector(s).getAttribute('aria-label') || document.querySelector(s).querySelector('[aria-label]')?.getAttribute('aria-label')", sel)
        assert label, sel
    # the Zoom list: a magnifier icon, no word
    assert app.locator(".zoomWrap .zoomIcon svg").count() == 1
    assert app.evaluate("() => document.querySelector('#zoomSel').selectedOptions[0].textContent.trim()") == ""
    assert app.get_attribute("#zoomSel", "aria-label") == "Zoom"


def test_the_follow_icon_changes_with_the_mode_and_stays_an_svg(app):
    seen = []
    for _ in range(3):
        seen.append(app.evaluate("() => document.querySelector('#followBtn').innerHTML"))
        app.click("#followBtn")
    assert len(set(seen)) == 3, "one icon per mode"
    assert all(h.startswith("<svg") for h in seen)


def test_settings_has_four_categories_and_the_sound_pane_holds_the_old_three(app):
    menu(app, "settings")
    cats = app.evaluate("() => [...document.querySelectorAll('#setCats .setCatBtn')].map(b => b.dataset.cat)")
    assert cats == ["sound", "keyboard", "view", "plugins"], cats
    settings_cat(app, "sound")
    for sel in ["#setOutput", "#setClickVol", "#setPitches input"]:
        expect(app.locator(f"#settingsModal .setCat[data-cat=sound] {sel}").first).to_be_visible()
    app.keyboard.press("Escape")


def test_no_visible_hint_repeats_its_select_or_tooltip(app):
    menu(app, "settings")
    dup = app.evaluate("""() => [...document.querySelectorAll('#settingsModal .phint')]
        .filter(h => h.offsetParent !== null && h.title && h.textContent.trim() && h.title.includes(h.textContent.trim().replace(/\\.$/, '')))
        .map(h => h.textContent.trim())""")
    assert dup == [], dup
    # "Plays on" repeats the select while the choice is System default: hidden then
    settings_cat(app, "sound")
    assert app.locator("#setOutputNow").is_hidden()
    app.keyboard.press("Escape")
