"""#700: DAW plugin page: the open role in the row, the ready line that fades, the first-use hint of the drop.

The plugin sends what these tests send: `role_open` in tracks_get (#690), the document state of the first open (plugin-states) and the delivery
states (plugin-deliver). The page only draws them. Host mode only: the standalone page has none of it (the last test)."""
import pytest

from test_host_page import FOUR, host_open
from test_host_firstopen import row, payload as states, give as give_states
from test_host_deliver import payload as deliver_payload, give as give_deliver, press_move
from test_host_song_time import TRACKS, rows_payload

K, S_, T, O = (n for n, _, _ in FOUR)


def role_open_stub(page, open_names):
    """B.tracks answers like the plugin: the real answer of the project with `role_open` set for the names in `open_names`."""
    page.evaluate("""names => { const real = B.tracks.__real || B.tracks; B.tracks.__real = real;
      B.tracks = Object.assign(async sid => { const r = await real(sid); for (const [n, t] of Object.entries(r.tracks)) t.role_open = names.includes(n); return r; }, { __real: real }); }""", open_names)


def ring(page):
    return page.evaluate("() => [...document.querySelectorAll('#lanesScroll .track')].map(r => [r.dataset.name, !!r.querySelector('.thead .roleOpen')])")


@pytest.fixture
def tracks_page(host_app, make_project):
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    yield host_app
    host_app.evaluate("() => { if (B.tracks.__real) B.tracks = B.tracks.__real; }")


def test_a_row_with_an_open_role_shows_a_state_and_one_click_opens_the_role_choice(tracks_page):
    page = tracks_page
    role_open_stub(page, [O])
    page.evaluate("() => refreshTrackMeta()")
    page.wait_for_function("() => document.querySelector('#lanesScroll .thead .roleOpen')")
    assert ring(page) == [[K, False], [S_, False], [T, False], [O, True]], "only the row with an open role has the state"
    b = page.locator(f"#lanesScroll .track[data-name='{O}'] .roleOpen")
    assert b.get_attribute("aria-label").startswith("Choose the role") and "Click to choose" in b.get_attribute("title")
    assert page.evaluate(f"() => document.querySelector(\"#lanesScroll .track[data-name='{O}'] .roleOpen\").innerText") == "", "a state, no sentence"
    b.click()
    page.wait_for_function("() => document.activeElement && document.activeElement.id === 'insRoleSel'")
    assert page.evaluate("() => S.selTrack") == O, "the click selects the track and puts the focus on the role"
    # a role set by hand closes it: the state goes (the plugin answers role_open false once the user set the role; the reload asks it)
    role_open_stub(page, [])
    page.evaluate(f"async () => {{ await setTrackRole({O!r}, 'cymbal', {{ source: 'user' }}); }}")
    page.wait_for_function("() => !document.querySelector('#lanesScroll .thead .roleOpen')")
    # role_open false from the plugin: no state anywhere
    role_open_stub(page, [])
    page.evaluate("() => refreshTrackMeta()")
    assert ring(page) == [[K, False], [S_, False], [T, False], [O, False]]


def test_the_ready_line_fades_after_its_time_and_a_repeated_state_does_not_bring_it_back(host_app, make_project):
    page = host_app
    host_open(page, make_project(tracks=FOUR, seconds=6.0))
    page.evaluate("""() => { B.hostStates = async () => null; HST.init(); HST.fadeMs = 400; }""")
    rows = [row("q1", "Kick In", "done", "Kick In: 12 hits", [K], hits=12)]
    text = "All 1 tracks are ready: 12 hits."
    try:
        give_states(page, states(rows, "done", text, gen=1))
        assert page.evaluate("() => document.getElementById('hstLine').classList.contains('hstQuiet')") is False, "the line shows first"
        # no further push, no paint: the line must go by its own timer (the defect: it stayed, nothing painted after the time)
        page.wait_for_function("() => document.getElementById('hstLine').classList.contains('hstQuiet')", timeout=3000)
        # the same state again, as the plugin repeats it (a poll, a push, a page sync): the line stays quiet
        for gen in (2, 3):
            give_states(page, states(rows, "done", text, gen=gen))
            page.wait_for_timeout(120)
            assert page.evaluate("() => document.getElementById('hstLine').classList.contains('hstQuiet')") is True, f"the same state (gen {gen}) shows the line again"
        # a CHANGE of the state (a new hit count) shows it again, and it fades again
        give_states(page, states(rows, "done", "All 1 tracks are ready: 13 hits.", gen=4))
        assert page.evaluate("() => document.getElementById('hstLine').classList.contains('hstQuiet')") is False
        page.wait_for_function("() => document.getElementById('hstLine').classList.contains('hstQuiet')", timeout=3000)
    finally:
        page.evaluate("() => { HST.fadeMs = HST_FADE_MS; HST.st = null; HST.gen = -1; HST.doneAt = 0; HST.paint(); }")


def test_the_toolbar_handle_has_a_first_use_hint_of_at_most_eight_words_that_goes_with_the_first_press(host_app, make_project):
    page = host_app
    host_open(page, make_project(tracks=TRACKS, seconds=6.0))
    page.evaluate("() => { setTrackHeight('large'); }")
    page.evaluate("p => { HT.take(p); }", rows_payload())
    page.evaluate("""() => { window.__calls = []; DLV.fault = ''; DLV.hintGone = false;
      B.deliverTake = async items => ({ files: items.map((it, i) => '/x/' + it.row + '_' + it.kind + i) });
      B.deliverWant = async kind => null; DLV.init(); }""")
    try:
        assert page.locator("#dlvFirst").count() == 0, "no handle ready: no hint"
        give_deliver(page, deliver_payload())
        page.wait_for_selector("#dlvFirst", state="visible")
        text = page.inner_text("#dlvFirst")
        assert text == "Drag to the session start, not the clip" and len(text.split()) <= 8
        assert page.locator("#dlvFirst svg").count() == 1, "an icon of the drop position"
        assert page.evaluate("() => getComputedStyle(document.getElementById('dlvFirst')).backgroundColor") == "rgb(77, 163, 255)", "an accent background: hard to miss"
        top = page.evaluate("() => document.getElementById('lanesScroll').getBoundingClientRect().top")
        give_deliver(page, deliver_payload(gen=2))
        assert page.locator("#dlvFirst").count() == 1, "one hint, not one per state"
        assert page.evaluate("() => document.getElementById('lanesScroll').getBoundingClientRect().top") == top, "the hint moves no lane"
        # the press shows the banner (it stays), and ends the hint for good
        box = page.locator("#dlvBar .dlvH").bounding_box()
        page.mouse.move(box["x"] + box["width"] / 2, box["y"] + box["height"] / 2); page.mouse.down()
        page.wait_for_selector("#dlvDrop", state="visible")
        assert page.inner_text("#dlvDrop") == "Drop at the session start"
        assert page.locator("#dlvFirst").count() == 0
        page.mouse.up()
        page.wait_for_function("() => !document.getElementById('dlvDrop')")
        give_deliver(page, deliver_payload(gen=3))
        assert page.locator("#dlvFirst").count() == 0, "after the first press the hint does not come back"
    finally:
        page.evaluate("() => { DLV.hintGone = false; DLV.st = null; DLV.paint(); HT.rows = []; HT.gen = 0; HT.rebuild(); HT.paint(); }")


def test_the_standalone_page_has_no_open_role_state_and_no_hint(app, make_project):
    from app_support import open_project
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    assert app.evaluate("() => [document.querySelectorAll('.roleOpen').length, document.querySelectorAll('#dlvFirst').length]") == [0, 0]
