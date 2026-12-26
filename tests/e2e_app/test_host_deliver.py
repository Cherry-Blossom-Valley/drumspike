"""#576: the drag handles of the DAW (DAW plugin M1c3).

The plugin makes the MIDI and spike files of every DAW track in the background and gives their states (plugins/ara/src/prepare.rs: the shell
command plugin_deliver_state and the page event plugin-deliver). static/deliver.js shows them as handles (#673): three icon handles in the header
of a row, ONE handle with a kind menu in the toolbar, no state text, the drop hint only as a banner during a press. These tests send the payload the plugin sends. The plugin side has its own stages (plugins/ara/check.py, deliver-*).
The standalone app has none of it: the last tests (they also run once with the fault `leak`, which must make the check fail)."""
import pytest

from test_host_page import FOUR, host_open
from test_host_song_time import TRACKS, rows_payload
from layout_audit import arm, audit, describe

S_READY = {"state": "ready", "n": 1, "why": ""}
S_PREP = {"state": "preparing", "n": 0, "why": ""}
S_OFF = {"state": "off", "n": 0, "why": "press to prepare"}
S_NONE = {"state": "none", "n": 0, "why": "no hits"}


def err(why):
    return {"state": "error", "n": 0, "why": why}


def payload(gen=1, midi=S_READY, spike=S_OFF, audio=S_OFF, merged=S_READY, used=None, rows_reversed=False):
    ids = [("q1", "Drums"), ("q2", "Toms"), ("s3", FOUR[3][0])]
    if rows_reversed:
        ids = ids[::-1]   # a moved DAW track: the plugin lists the rows in the new order
    srcs = {"q1": [FOUR[0][0], FOUR[1][0]], "q2": [FOUR[2][0]], "s3": [FOUR[3][0]]}
    return {"gen": gen, "rows": [{"id": i, "name": n, "srcs": srcs[i], "midi": midi, "spike": spike, "audio": audio} for i, n in ids],
            "merged": merged, "used": used or {"spike": False, "audio": False}, "hint": "Drop at the start of the session, not at the clip"}


@pytest.fixture
def host(host_app, make_project):
    host_open(host_app, make_project(tracks=TRACKS, seconds=6.0))
    host_app.evaluate("() => { setTrackHeight('large'); }")
    host_app.evaluate("p => { HT.take(p); }", rows_payload())
    host_app.evaluate("""() => {
      window.__calls = []; DLV.fault = '';
      B.deliverTake = async items => { window.__calls.push(['take', items]); return { files: items.map((it, i) => '/x/' + it.row + '_' + it.kind + i) }; };
      B.deliverWant = async kind => { window.__calls.push(['want', kind]); return null; };
      DLV.init(); }""")
    yield host_app
    host_app.evaluate("() => { DLV.st = null; DLV.paint(); HT.rows = []; HT.gen = 0; HT.rebuild(); HT.paint(); }")


def give(page, p):
    page.evaluate("p => DLV.take(p)", p)
    page.wait_for_function("() => !FR.raf && FR.flags === 0")


def handles(page, where):
    return page.evaluate("""w => [...document.querySelectorAll(w + ' .dlvH')].map(h => ({kind: h.dataset.kind, state: h.dataset.state,
        text: h.getAttribute('aria-label').split(', ').slice(1).join(', '), shown: h.innerText, title: h.title, aria: h.getAttribute('aria-label')}))""", where)


def press_move(page, selector, move=12):
    box = page.locator(selector).first.bounding_box()
    x, y = box["x"] + box["width"] / 2, box["y"] + box["height"] / 2
    page.mouse.move(x, y); page.mouse.down(); page.mouse.move(x + move, y + 2, steps=3); page.mouse.up()


def pointer_back(page):
    """#679: after a drag the banner waits for the pointer (two listeners on the document); a move with no button down ends the wait."""
    page.wait_for_function("() => document.getElementById('stMsg').textContent.startsWith('Dragged')")
    page.mouse.move(5, 300)
    page.wait_for_function("() => !document.getElementById('dlvDrop') && !DLV.bannerOff")


def test_every_row_header_has_three_handles_and_the_toolbar_one(host):
    give(host, payload())
    home = host.evaluate("() => [...document.querySelectorAll('#lanesScroll .track')].filter(r => !r.classList.contains('hostMerged') && r.querySelector('.tdel')).length")
    assert home == 3, "one strip per DAW track (the merged DOM row of the second source has none)"
    row = handles(host, "#lanesScroll .track[data-name='%s'] .tdel" % FOUR[0][0])
    assert [h["kind"] for h in row] == ["midi", "spike", "audio"]
    assert [h["state"] for h in row] == ["ready", "off", "off"]
    assert [h["text"] for h in row] == ["1 file ready", "press to prepare", "press to prepare"], "the whole state is in the aria-label"
    bar = handles(host, "#dlvBar")
    assert [h["kind"] for h in bar] == ["midi"] and bar[0]["state"] == "ready", "#673: ONE handle in the top bar, the kind MIDI by default"
    assert host.inner_text("#dlvBar .dlvH") == "MIDI", "the handle shows the name of the kind and no state text"
    old = ["Drag MIDI", "Drag spikes", "Drag all", "Drag merged MIDI"]
    assert host.evaluate("(old) => [...document.querySelectorAll('#topbar *')].filter(e => old.some(w => e.innerText === w || (e.getAttribute('title') || '').startsWith(w) || (e.getAttribute('aria-label') || '').startsWith(w))).length", old) == 0
    assert host.locator("#dlvHint").count() == 0, "no permanent hint"
    assert all("Drop at the start of the session" in h["title"] for h in row + bar), "the full hint is in every tooltip"
    assert "current tempo map" in row[0]["title"] and "current tempo map" in bar[0]["title"]
    assert "for all DAW tracks" in bar[0]["aria"] and "Drag it into your DAW with the mouse" in bar[0]["title"]


def test_a_ready_handle_says_how_many_files_are_ready_with_the_right_plural(host):
    """#644 finding 6: "ready 1" did not say what is ready. 0, 1 and 2 files in the tooltip and the aria-label (#673: no count on the page)."""
    r1, r2 = {"state": "ready", "n": 1, "why": ""}, {"state": "ready", "n": 2, "why": ""}
    give(host, payload(midi=r1, spike=r2, audio=S_NONE))
    row = handles(host, "#lanesScroll .track[data-name='%s'] .tdel" % FOUR[0][0])
    assert [h["text"] for h in row] == ["1 file ready", "2 files ready", "no hits"]
    assert "1 file ready." in row[0]["title"] and "2 files ready." in row[1]["title"] and row[2]["title"].startswith("Audio spike: no hits")
    assert host.evaluate("() => document.querySelector(\"#lanesScroll .track .dlvH[data-kind='midi']\").getAttribute('aria-label')") == "MIDI, 1 file ready"
    assert handles(host, "#dlvBar")[0]["text"].endswith(" file ready") or handles(host, "#dlvBar")[0]["text"].endswith(" files ready")
    assert host.evaluate("() => [0, 1, 2].map(n => DLV.text({ state: 'ready', n, why: '' }))") == ["0 files ready", "1 file ready", "2 files ready"]
    assert host.evaluate("() => DLV.text({ state: 'none', n: 0, why: 'no hits' })") == "no hits"
    # the plugin stages read the kind and the state of a handle, never its text: the machine-readable part stays
    assert [h["state"] for h in row] == ["ready", "ready", "none"]


def choose_kind(page, kind):
    page.locator("#dlvBar .dlvC").click()
    page.wait_for_selector("#dlvMenu .dlvKind")
    page.locator("#dlvMenu .dlvKind[data-kind='%s']" % kind).click()
    page.wait_for_function("k => document.querySelector('#dlvBar .dlvH').dataset.kind === k && !document.getElementById('dlvMenu')", arg=kind)


def test_a_state_is_one_of_ready_preparing_error_and_press_to_prepare(host):
    give(host, payload(midi=err("sources of one DAW track have different sample rates"), spike=S_PREP))
    row = handles(host, "#lanesScroll .track[data-name='%s'] .tdel" % FOUR[0][0])
    assert row[0]["state"] == "error" and row[0]["text"] == "error, press to retry" and "sample rates" in row[0]["title"]
    assert row[1]["state"] == "preparing" and row[1]["text"] == "preparing…"
    bar = handles(host, "#dlvBar")
    assert bar[0]["state"] == "error", "one row in error makes the toolbar handle an error"
    choose_kind(host, "spike")
    assert handles(host, "#dlvBar")[0]["state"] == "preparing"
    choose_kind(host, "midi")
    give(host, payload(gen=2, midi=S_NONE, spike=S_NONE, audio=S_NONE, merged=S_NONE))
    assert handles(host, "#dlvBar")[0]["state"] == "none"


def test_only_a_ready_handle_drags_and_the_drag_asks_for_its_items(host):
    give(host, payload(spike=S_PREP))
    sel = "#lanesScroll .track[data-name='%s'] .dlvH[data-kind='midi']" % FOUR[0][0]
    press_move(host, sel)
    host.wait_for_function("() => window.__calls.length > 0")
    assert host.evaluate("() => window.__calls[0]") == ["take", [{"row": "q1", "kind": "midi"}]]
    assert host.evaluate("() => (window.__DS_DRAG__ || []).length") == 1
    host.evaluate("() => { window.__calls.length = 0; window.__DS_DRAG__ = []; }")
    press_move(host, "#lanesScroll .track[data-name='%s'] .dlvH[data-kind='spike']" % FOUR[0][0])   # preparing: no drag
    choose_kind(host, "spike")
    assert handles(host, "#dlvBar")[0]["state"] == "preparing"
    press_move(host, "#dlvBar .dlvH[data-kind='spike']")   # preparing: no drag, no new work
    host.wait_for_timeout(200)
    assert host.evaluate("() => [window.__calls, (window.__DS_DRAG__ || []).length]") == [[], 0]
    choose_kind(host, "midi")


def test_a_press_on_press_to_prepare_starts_the_preparation_and_drags_nothing(host):
    give(host, payload())
    choose_kind(host, "spike")
    box = host.locator("#dlvBar .dlvH[data-kind='spike']").bounding_box()
    host.mouse.click(box["x"] + 5, box["y"] + 5)
    host.wait_for_function("() => window.__calls.length > 0")
    assert host.evaluate("() => window.__calls") == [["want", "spike"]]
    assert host.evaluate("() => (window.__DS_DRAG__ || []).length") == 0


def test_the_toolbar_handle_carries_the_chosen_kind_of_all_rows(host):
    give(host, payload(spike=S_READY, audio=S_READY, used={"spike": True, "audio": True}))
    press_move(host, "#dlvBar .dlvH")
    host.wait_for_function("() => window.__calls.length > 0")
    items = host.evaluate("() => window.__calls[0][1]")
    assert sorted((i["row"], i["kind"]) for i in items) == [("q1", "midi"), ("q2", "midi"), ("s3", "midi")]
    for kind, name in (("spike", "Spikes"), ("audio", "Audio spikes")):
        choose_kind(host, kind)
        assert host.inner_text("#dlvBar .dlvH") == name
        host.evaluate("() => { window.__calls.length = 0; }")
        press_move(host, "#dlvBar .dlvH")
        host.wait_for_function("() => window.__calls.length > 0")
        items = host.evaluate("() => window.__calls[0][1]")
        assert sorted((i["row"], i["kind"]) for i in items) == [(r, kind) for r in ("q1", "q2", "s3")], "the items of the take name the chosen kind"
    choose_kind(host, "merged")
    assert host.inner_text("#dlvBar .dlvH") == "Merged MIDI"
    host.evaluate("() => { window.__calls.length = 0; }")
    press_move(host, "#dlvBar .dlvH")
    host.wait_for_function("() => window.__calls.length > 0")
    assert host.evaluate("() => window.__calls[0]") == ["take", [{"row": "", "kind": "merged"}]]
    choose_kind(host, "midi")


def test_the_kind_menu_offers_merged_midi_only_with_two_tracks_and_the_choice_survives_a_reload(host):
    give(host, payload(spike=S_READY, used={"spike": True, "audio": False}))
    host.locator("#dlvBar .dlvC").click()
    host.wait_for_selector("#dlvMenu .dlvKind")
    assert host.evaluate("() => [...document.querySelectorAll('#dlvMenu .dlvKind')].map(e => [e.dataset.kind, e.textContent])") == [
        ["midi", "MIDI"], ["merged", "Merged MIDI"], ["spike", "Spikes"], ["audio", "Audio spikes"]]
    assert host.evaluate("() => document.querySelector('#dlvMenu .dlvKind[aria-checked=true]').dataset.kind") == "midi"
    host.keyboard.press("Escape")
    assert host.locator("#dlvMenu").count() == 0
    one = payload(); one["rows"] = one["rows"][:1]
    give(host, dict(one, gen=2))
    host.locator("#dlvBar .dlvC").click()
    host.wait_for_selector("#dlvMenu .dlvKind")
    assert host.evaluate("() => [...document.querySelectorAll('#dlvMenu .dlvKind')].map(e => e.dataset.kind)") == ["midi", "spike", "audio"], "one DAW track: no merged MIDI"
    host.keyboard.press("Escape")
    give(host, dict(payload(), gen=3))
    choose_kind(host, "spike")
    stored = host.evaluate("() => window.localStorage.getItem('dsHostDeliverKind')")
    assert stored == "spike"
    # a reload of the page: the module state is gone, the storage stays
    host.evaluate("() => { DLV.pick = null; DLV.st = null; DLV.paint(); }")
    give(host, dict(payload(), gen=4))
    assert host.inner_text("#dlvBar .dlvH") == "Spikes" and host.evaluate("() => document.querySelector('#dlvBar .dlvH').dataset.kind") == "spike"
    host.evaluate("() => { window.localStorage.setItem('dsHostDeliverKind', 'midi'); DLV.pick = null; DLV.paint(); }")


def test_a_refused_take_shows_the_reason_and_asks_the_plugin_again(host):
    give(host, payload())
    host.evaluate("""() => { window.__asked = 0; B.deliverTake = async () => { throw new Error('Kick In: preparing'); };
      B.deliverState = async () => { window.__asked++; return null; }; }""")
    press_move(host, "#lanesScroll .track[data-name='%s'] .dlvH[data-kind='midi']" % FOUR[0][0])
    host.wait_for_function("() => window.__asked > 0")
    assert "preparing" in host.inner_text("#stMsg")


def test_a_preparing_handle_is_asked_about_again_by_the_page(host):
    host.evaluate("() => { window.__asked = 0; B.deliverState = async () => { window.__asked++; return null; }; }")
    give(host, payload(midi=S_PREP))
    host.wait_for_function("() => window.__asked > 0", timeout=4000)


def track_listeners(page):
    """Counts the listeners that the page adds to `document` and has not removed (type, function, capture)."""
    page.evaluate("""() => { if (window.__ls) return; window.__ls = new Map(); window.__synth = 0;
      const add = document.addEventListener.bind(document), rem = document.removeEventListener.bind(document);
      const key = (t, o) => t + '|' + (o === true || (o && o.capture) ? 'c' : 'b');
      document.addEventListener = (t, f, o) => { const m = window.__ls.get(key(t, o)) || new Set(); m.add(f); window.__ls.set(key(t, o), m); return add(t, f, o); };
      document.removeEventListener = (t, f, o) => { const m = window.__ls.get(key(t, o)); if (m) m.delete(f); return rem(t, f, o); };
      add('mousedown', e => { if (!e.isTrusted) window.__synth++; }, true); }""")


def listeners(page):
    return page.evaluate("() => [...window.__ls.values()].reduce((n, s) => n + s.size, 0)")


def open_menu(host, name):
    host.locator("#lanesScroll .track[data-name='%s'] .dlvM" % name).click()
    host.wait_for_selector("#dlvMenu .dlvItem")


def test_a_small_row_and_a_narrow_window_collapse_the_three_handles_to_one_and_a_menu(host):
    give(host, payload())
    host.evaluate("() => { setTrackHeight('small'); DLV.paint(); }")
    host.wait_for_function("() => !FR.raf && FR.flags === 0")
    row = handles(host, "#lanesScroll .track[data-name='%s'] .tdel" % FOUR[0][0])
    assert [h["kind"] for h in row] == ["one"], row
    open_menu(host, FOUR[0][0])
    labels = host.evaluate("() => [...document.querySelectorAll('#dlvMenu .dlvItem')].map(b => b.textContent)")
    assert [l.split(":")[0] for l in labels] == ["MIDI", "Spike", "Audio spike"]
    host.keyboard.press("Escape")
    assert host.locator("#dlvMenu").count() == 0
    host.evaluate("() => { setTrackHeight('large'); DLV.paint(); }")
    assert len(handles(host, "#lanesScroll .track[data-name='%s'] .tdel" % FOUR[0][0])) == 3


def test_a_ready_menu_item_is_a_drag_source_and_no_listener_is_left_after_the_menu_closes(host):
    give(host, payload())
    host.evaluate("() => { setTrackHeight('small'); DLV.paint(); }")
    host.wait_for_function("() => !FR.raf && FR.flags === 0")
    track_listeners(host)
    before = listeners(host)
    open_menu(host, FOUR[0][0])
    assert listeners(host) > before, "the open menu has its listeners"
    press_move(host, "#dlvMenu .dlvItem[data-kind='midi']")
    host.wait_for_function("() => window.__calls.length > 0")
    assert host.evaluate("() => window.__calls[0]") == ["take", [{"row": "q1", "kind": "midi"}]], "a press and a move on the item is the drag: no click first"
    assert host.locator("#dlvMenu").count() == 0, "the menu closed with the drag"
    pointer_back(host)
    assert listeners(host) == before, "no listener of the handles or the menu is left on the document"
    assert host.evaluate("() => window.__synth") == 0, "no synthetic mouse event anywhere"
    # closed by a click away
    open_menu(host, FOUR[0][0])
    host.mouse.click(5, 300)
    assert host.locator("#dlvMenu").count() == 0
    assert listeners(host) == before
    host.evaluate("() => { setTrackHeight('large'); DLV.paint(); }")


def test_a_mouse_move_after_a_click_on_a_menu_item_starts_no_drag(host):
    give(host, payload())
    host.evaluate("() => { setTrackHeight('small'); DLV.paint(); }")
    host.wait_for_function("() => !FR.raf && FR.flags === 0")
    open_menu(host, FOUR[0][0])
    box = host.locator("#dlvMenu .dlvItem[data-kind='spike']").bounding_box()
    host.mouse.click(box["x"] + 5, box["y"] + 5)   # press to prepare: the work starts, nothing is dragged
    host.wait_for_function("() => window.__calls.length > 0")
    assert host.evaluate("() => window.__calls") == [["want", "spike"]]
    host.evaluate("() => { window.__calls.length = 0; window.__DS_DRAG__ = []; }")
    host.mouse.move(box["x"] + 200, box["y"] + 100, steps=5)
    host.mouse.move(box["x"] + 10, box["y"] + 10, steps=5)
    host.wait_for_timeout(200)
    assert host.evaluate("() => [window.__calls.length, (window.__DS_DRAG__ || []).length]") == [0, 0]
    host.evaluate("() => { setTrackHeight('large'); DLV.paint(); }")


def test_the_narrow_toolbar_has_the_same_single_handle_and_no_text_button(host):
    give(host, payload())
    host.set_viewport_size({"width": 480, "height": 700})
    host.evaluate("() => DLV.paint()")
    assert host.locator("#dlvBar .dlvH").count() == 1 and host.locator("#dlvBar .dlvM").count() == 0
    assert host.evaluate("() => [...document.querySelectorAll('#topbar button, #topbar [role=button]')].filter(e => e.innerText.trim() === 'Drag…').length") == 0
    track_listeners(host)
    before = listeners(host)
    choose_kind(host, "merged")
    assert host.inner_text("#dlvBar .dlvH") == "Merged MIDI"
    press_move(host, "#dlvBar .dlvH")
    host.wait_for_function("() => window.__calls.length > 0")
    assert host.evaluate("() => window.__calls[0]") == ["take", [{"row": "", "kind": "merged"}]]
    pointer_back(host)
    assert listeners(host) == before, "no listener of the handle or the menu is left on the document"
    choose_kind(host, "midi")
    host.set_viewport_size({"width": 1280, "height": 720})
    host.evaluate("() => DLV.paint()")


def test_a_handle_is_a_button_with_a_label_and_the_keyboard_prepares_and_retries(host):
    give(host, payload(midi=err("it failed"), spike=S_OFF))
    h = host.locator("#lanesScroll .track[data-name='%s'] .dlvH[data-kind='midi']" % FOUR[0][0])
    assert h.get_attribute("role") == "button" and h.get_attribute("tabindex") == "0"
    assert h.get_attribute("aria-label") == "MIDI, error, press to retry"
    assert "Press to try again" in h.get_attribute("title")
    h.focus(); host.keyboard.press("Enter")   # error: a new try
    host.wait_for_function("() => window.__calls.length > 0")
    assert host.evaluate("() => window.__calls[0]") == ["want", "midi"]
    host.evaluate("() => { window.__calls.length = 0; }")
    s = host.locator("#lanesScroll .track[data-name='%s'] .dlvH[data-kind='spike']" % FOUR[0][0])
    assert s.get_attribute("aria-label") == "Spike, press to prepare"
    s.focus(); host.keyboard.press(" ")
    host.wait_for_function("() => window.__calls.length > 0")
    assert host.evaluate("() => window.__calls[0]") == ["want", "spike"]
    # a press on an error handle (mouse) is a new try as well
    host.evaluate("() => { window.__calls.length = 0; }")
    box = h.bounding_box()
    host.mouse.click(box["x"] + 5, box["y"] + 5)
    host.wait_for_function("() => window.__calls.length > 0")
    assert host.evaluate("() => window.__calls[0]") == ["want", "midi"]


def test_the_drop_hint_is_not_in_the_page_at_rest_shows_on_a_press_on_a_ready_handle_and_goes_with_the_release(host):
    give(host, payload())
    assert host.locator("#dlvDrop").count() == 0, "at rest the page has no hint"
    assert host.evaluate("() => document.body.innerText.includes('Drop at')") is False
    box = host.locator("#dlvBar .dlvH").bounding_box()
    x, y = box["x"] + box["width"] / 2, box["y"] + box["height"] / 2
    lanes_before = host.evaluate("() => document.getElementById('lanesScroll').getBoundingClientRect().top")
    host.mouse.move(x, y); host.mouse.down()
    host.wait_for_selector("#dlvDrop", state="visible")
    assert host.inner_text("#dlvDrop") == "Drop at the session start"
    assert host.evaluate("() => document.getElementById('lanesScroll').getBoundingClientRect().top") == lanes_before, "the banner moves no lane"
    assert host.evaluate("() => getComputedStyle(document.getElementById('dlvDrop')).backgroundColor") == "rgb(77, 163, 255)", "an accent background: hard to miss"
    host.mouse.up()
    host.wait_for_function("() => !document.getElementById('dlvDrop')")
    # a press on a handle that is not ready shows no banner
    choose_kind(host, "spike")
    box = host.locator("#dlvBar .dlvH").bounding_box()
    host.mouse.move(box["x"] + 5, box["y"] + 5); host.mouse.down()
    host.wait_for_timeout(150)
    assert host.locator("#dlvDrop").count() == 0
    host.mouse.up()
    choose_kind(host, "midi")
    # #679: the drag call answers when the system drag STARTS; the banner stays until the pointer is back in the page with no button down
    press_move(host, "#lanesScroll .track[data-name='%s'] .dlvH[data-kind='midi']" % FOUR[0][0])
    host.wait_for_function("() => (window.__DS_DRAG__ || []).length > 0 && document.getElementById('stMsg').textContent.startsWith('Dragged')")
    assert host.locator("#dlvDrop").count() == 1, "the banner outlives the answer of the drag call"
    host.evaluate("() => document.dispatchEvent(new MouseEvent('mousemove', {buttons: 1, bubbles: true}))")
    assert host.locator("#dlvDrop").count() == 1, "a move with the button down (the drag itself) keeps it"
    host.evaluate("() => document.dispatchEvent(new MouseEvent('mousemove', {buttons: 0, bubbles: true}))")
    assert host.locator("#dlvDrop").count() == 0, "the pointer is back: the banner goes"
    # Escape and the time limit end it too; a new press starts a new banner with no old timer
    for end in ("() => document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true}))", None):
        if end is None:
            host.evaluate("() => { DLV.BANNER_MS = 200; }")
        host.evaluate("() => { DLV.banner(true); DLV.bannerEnd(); }")
        assert host.locator("#dlvDrop").count() == 1
        if end:
            host.evaluate(end)
        else:
            host.wait_for_timeout(400)
        assert host.locator("#dlvDrop").count() == 0
    # a window blur after the drag started does not take the banner (the old listener stayed for ever)
    host.evaluate("() => { DLV.BANNER_MS = 30000; DLV.banner(true); DLV.bannerEnd(); window.dispatchEvent(new Event('blur')); }")
    assert host.locator("#dlvDrop").count() == 1
    host.evaluate("() => DLV.bannerOff()")
    assert host.locator("#dlvDrop").count() == 0


def test_a_row_the_page_cannot_show_is_named_in_the_tooltip_of_the_toolbar_handle(host):
    give(host, payload())
    assert "no handle in the header" not in host.get_attribute("#dlvBar .dlvH", "title")
    host.evaluate("() => { HT.dropped = 2; DLV.repaint(); }")
    assert "2 DAW tracks have no handle in the header: use the handle in the top bar" in host.get_attribute("#dlvBar .dlvH", "title")
    host.evaluate("() => { HT.dropped = 0; DLV.repaint(); }")


def standalone_state(page):
    return page.evaluate("""() => { DLV.take(%s); DLV.paint();
      return { strips: document.querySelectorAll('.tdel').length, bar: !!document.getElementById('dlvBar'), handles: document.querySelectorAll('.dlvH').length,
               extra: document.querySelectorAll('.dlvC, .dlvM, .dlvKind, .dlvD, #dlvDrop, #dlvMenu').length,
               focusable: [...document.querySelectorAll('.dlvH, .tdel *, .dlvBar *')].filter(e => e.tabIndex >= 0).length, host: hostMode() }; }""" % __import__("json").dumps(payload()))


def test_the_standalone_page_has_no_handle_and_nothing_focusable(app, make_project):
    app.evaluate("() => { DLV.fault = ''; }")
    s = standalone_state(app)
    assert s == {"strips": 0, "bar": False, "handles": 0, "extra": 0, "focusable": 0, "host": False}, s
    app.evaluate("() => DLV.banner(false)")   # no press on a handle can make the banner: the handles do not exist


def test_the_fault_run_leak_makes_the_standalone_check_fail(app):
    """deliver-standalone proves its own reach: with the handles leaking out of the mode the check above would fail."""
    app.evaluate("() => { DLV.fault = 'leak'; DLV.ready = true; }")
    try:
        s = standalone_state(app)
    finally:
        app.evaluate("() => { DLV.fault = ''; DLV.ready = false; DLV.st = null; document.getElementById('dlvBar')?.remove(); }")
    assert s["bar"] is True, "the fault shows the toolbar handles in the standalone page, so the check can fail"


# ---- #592: the handles of a row header fit the header ----

def strip_boxes(page, name):
    return page.evaluate("""n => {
      const row = document.querySelector(`#lanesScroll .track[data-name="${n}"]`), th = row.querySelector('.thead'), art = th.querySelector('.tart');
      const box = e => { const b = e.getBoundingClientRect(); return { l: b.left, r: b.right, t: b.top, b: b.bottom }; };
      const shown = e => !!e && e.checkVisibility({ visibilityProperty: true });
      return { head: box(th), art: shown(art) ? box(art) : null, collapsed: th.querySelector('.tdel').classList.contains('collapsed'),
        text: th.querySelector('.tdel').innerText.trim(), menu: !!th.querySelector('.tdel .dlvM'),
        hs: [...th.querySelectorAll('.tdel .dlvH')].map(h => ({ kind: h.dataset.kind, state: h.dataset.state, box: box(h), icon: shown(h.querySelector('.dlvI svg')), text: h.innerText.trim(),
          dot: shown(h.querySelector('.dlvD')), aria: h.getAttribute('aria-label'), title: h.title })) };
    }""", name)


@pytest.fixture
def heights(host):
    yield host
    host.evaluate("() => { document.documentElement.style.removeProperty('--thead-w'); setTrackHeight('large'); DLV.paint(); }")


def assert_fit(s):
    for h in s["hs"]:
        b, a = h["box"], s["art"]
        assert b["l"] >= s["head"]["l"] and b["r"] <= s["head"]["r"] and b["t"] >= s["head"]["t"] and b["b"] <= s["head"]["b"], (h["kind"], b, s["head"])
        assert b["r"] <= a["l"] or b["l"] >= a["r"] or b["b"] <= a["t"] or b["t"] >= a["b"], f"the handle {h['kind']} lies on the role drawing: {b} {a}"
    assert all(x["box"]["r"] <= y["box"]["l"] for x, y in zip(s["hs"], s["hs"][1:])), "no handle lies on the next one"


@pytest.mark.parametrize("height", ["medium", "large"])
def test_a_track_header_shows_three_icon_handles_with_no_visible_text_at_1316_px(heights, height):
    host = heights
    host.set_viewport_size({"width": 1316, "height": 680})
    host.evaluate("h => { setTrackHeight(h); DLV.paint(); }", height)
    give(host, payload())
    s = strip_boxes(host, FOUR[0][0])
    assert s["art"] is not None, "the role drawing shows at this height (else the test proves nothing)"
    assert not s["collapsed"] and [h["kind"] for h in s["hs"]] == ["midi", "spike", "audio"], s
    assert_fit(s)
    assert s["text"] == "" and all(h["icon"] and h["text"] == "" for h in s["hs"]), "icons only: no label, no count, no state text"
    assert [h["state"] for h in s["hs"]] == ["ready", "off", "off"]
    assert s["hs"][2]["aria"] == "Audio spike, press to prepare" and s["hs"][2]["title"].startswith("Audio spike: press to prepare"), "the whole text is in the label and the tooltip"
    give(host, payload(gen=2, midi=S_PREP, spike=err("no room"), audio=S_NONE))
    s = strip_boxes(host, FOUR[0][0])
    assert [h["state"] for h in s["hs"]] == ["preparing", "error", "none"] and s["text"] == ""
    assert [h["dot"] for h in s["hs"]] == [True, True, False], "the state is a dot (none has no dot)"
    # a new state arrives with no new paint of the strips (the poll): long counts keep the fit, the count only in the tooltip
    counts = [{"state": "ready", "n": n, "why": ""} for n in (999, 1234, 123456)]
    give(host, payload(gen=3, midi=counts[0], spike=counts[1], audio=counts[2]))
    s = strip_boxes(host, FOUR[0][0])
    assert not s["collapsed"] and s["text"] == "", s
    assert "1234 files ready" in s["hs"][1]["title"], "the tooltip has the whole count"
    assert_fit(s)


def test_a_header_that_is_too_narrow_for_the_three_falls_back_to_the_one_handle_with_the_menu(heights):
    host = heights
    host.evaluate("() => { setTrackHeight('medium'); DLV.paint(); }")
    give(host, payload())
    assert not strip_boxes(host, FOUR[0][0])["collapsed"], "the three fit the default header (else the test proves nothing)"
    host.evaluate("() => { document.documentElement.style.setProperty('--thead-w', '150px'); DLV.paint(); }")
    host.wait_for_function("() => !FR.raf && FR.flags === 0")
    s = strip_boxes(host, FOUR[0][0])
    assert s["collapsed"] and [h["kind"] for h in s["hs"]] == ["one"], s
    assert s["menu"] and s["text"] == "" and s["hs"][0]["text"] == "", "the one handle and its menu button show no text"
    host.locator("#lanesScroll .track[data-name='%s'] .dlvM" % FOUR[0][0]).click()
    host.wait_for_selector("#dlvMenu .dlvItem")
    assert host.evaluate("() => [...document.querySelectorAll('#dlvMenu .dlvItem')].map(b => b.dataset.kind)") == ["midi", "spike", "audio"]
    host.keyboard.press("Escape")


# ---- #835: the end of a drag reaches the page from the plugin ------------------------------------------------------------------------

def drag_end(page, drag, result):
    """The payload that the plugin pushes as the page event plugin-drag-end (plugins/ara/src/editor.rs `drag_end_payload`), through the handler of the event."""
    page.evaluate("p => DLV.dragEnd(p)", {"drag": drag, "result": result})


def start_plugin_drag(page, number):
    """A drag as the plugin answers it: the call of the system drag returns {drag: n} when the drag STARTS; no pointer event follows."""
    page.evaluate("n => { window.__dragAnswer = { drag: n }; B.dragFiles = async paths => window.__dragAnswer; }", number)
    press_move(page, "#lanesScroll .track[data-name='%s'] .dlvH[data-kind='midi']" % FOUR[0][0])
    page.wait_for_function("() => document.getElementById('stMsg').textContent.startsWith('Dragged')")


def msg(page):
    return page.evaluate("() => document.getElementById('stMsg').textContent")


def test_the_drop_hint_goes_when_the_plugin_says_the_drag_is_over_with_no_pointer_event(host):
    give(host, payload())
    start_plugin_drag(host, 1)
    assert host.locator("#dlvDrop").count() == 1, "the banner outlives the answer of the drag call"
    drag_end(host, 1, "dropped")
    assert host.locator("#dlvDrop").count() == 0, "the end of the drag removes the hint with no pointer, key or timer"
    assert host.evaluate("() => DLV.bannerOff") is None, "the wait of the fallback is gone too"
    assert msg(host).startswith("Dragged 1 item"), "a dropped drag keeps its text"


def test_a_late_end_of_drag_1_keeps_the_hint_of_drag_2(host):
    give(host, payload())
    start_plugin_drag(host, 1)
    # the second press comes before the end of the first drag arrives: the hint of drag 2 shows while its call has not answered yet
    host.evaluate("() => { DLV.banner(true); }")
    drag_end(host, 1, "cancelled")
    assert host.locator("#dlvDrop").count() == 1, "an end of an old drag does not touch the hint of the new press"
    host.evaluate("() => { window.__dragAnswer = { drag: 2 }; }")
    press_move(host, "#lanesScroll .track[data-name='%s'] .dlvH[data-kind='midi']" % FOUR[0][0])
    host.wait_for_function("() => DLV.cur === 2")
    drag_end(host, 1, "dropped")
    assert host.locator("#dlvDrop").count() == 1, "a late end of drag 1 keeps the hint of drag 2"
    assert msg(host).startswith("Dragged 1 item")
    drag_end(host, 2, "dropped")
    assert host.locator("#dlvDrop").count() == 0


def test_a_cancelled_drag_removes_the_hint_and_the_status_line_does_not_say_dragged(host):
    give(host, payload())
    start_plugin_drag(host, 3)
    drag_end(host, 3, "cancelled")
    assert host.locator("#dlvDrop").count() == 0
    assert "Dragged" not in msg(host) and msg(host) == "Drag cancelled"
    # the end came before the answer of the call (a quick drop): the same result, no "Dragged" text at any time afterwards
    host.evaluate("() => { B.dragFiles = async paths => { DLV.dragEnd({ drag: 4, result: 'cancelled' }); return { drag: 4 }; }; }")
    press_move(host, "#lanesScroll .track[data-name='%s'] .dlvH[data-kind='midi']" % FOUR[0][0])
    host.wait_for_function("() => DLV.cur === 4")
    assert host.locator("#dlvDrop").count() == 0 and msg(host) == "Drag cancelled"


def test_the_end_of_a_gate_run_drag_and_a_foreign_payload_end_nothing(host):
    give(host, payload())
    start_plugin_drag(host, 5)
    drag_end(host, 5, "test")   # a gate run: a private pasteboard, no drop happened
    assert host.locator("#dlvDrop").count() == 1
    assert host.evaluate("() => [DLV.dragEnd(null), DLV.dragEnd({ drag: 'x', result: 'dropped' }), DLV.dragEnd({ drag: 5 })]") == [False, False, False]
    assert host.locator("#dlvDrop").count() == 1
    host.evaluate("() => DLV.bannerOff()")


# ---- #836: a moved DAW track ----------------------------------------------------------------------------------------------------------

def settle(page):
    page.wait_for_function("() => !FR.raf && FR.flags === 0")
    page.wait_for_timeout(150)


def strips(page):
    """Per row with a strip: [name, number of handles in the header, collapsed?]."""
    return page.evaluate("""() => [...document.querySelectorAll('#lanesScroll .track')].filter(r => r.querySelector('.tdel')).map(r => {
      const s = r.querySelector('.tdel'); return [r.dataset.name, s.querySelectorAll('.dlvH').length, s.classList.contains('collapsed')]; })""")


def move_daw_track(page):
    """The DAW track moved to another place, as the plugin tells the page: the payload of the delivery and of the regions with the rows in the new order and
    the answer of `tracks_get` with `order` sorted by it, in the same turn (the shell reloads the project on the event `plugin-reload`, the other events come
    in the same batch). Returns the new order of the page."""
    order = page.evaluate("() => S.order.slice()")
    new = order[::-1]
    page.evaluate("""async ([new_order, deliver, regions]) => {
      const get = B.tracks.bind(B); B.tracks = async sid => ({ ...(await get(sid)), order: new_order });
      HT.take(regions); DLV.take(deliver);   // the events of the batch, then the reload that the shell starts
      await loadProject(); }""", [new, payload(gen=2, rows_reversed=True), reversed_regions()])
    page.wait_for_function("() => S.loaded > 0 && !FR.raf && FR.flags === 0")
    return new


def reversed_regions():
    p = rows_payload(gen=2)
    p["rows"] = p["rows"][::-1]
    return p


def test_a_moved_daw_track_keeps_the_three_row_icons_and_the_selected_hit(host):
    """#836. The rows have saved heights (low rows: the role drawing is hidden, so the header has room for three icons). A rebuild of the rows builds
    them WITHOUT those heights first (loadProject applies them after its awaits), so the room that the strips are measured in is the one with the
    drawing: too narrow for three icons. The page must give the final layout its form, and it must keep the selected hit."""
    host.evaluate("() => document.documentElement.style.setProperty('--thead-w', '170px')")
    host.evaluate("() => { B.rowHeightsGet = async () => ({ heights: Object.fromEntries(S.order.map(n => [n, 0.05])) }); }")
    host.evaluate("async () => { await loadProject(); }")
    give(host, payload())
    settle(host)
    first = host.evaluate("() => S.order[0]")
    before = strips(host)
    assert before and all(n == 3 and not c for _, n, c in before), f"low rows have room for three icons: {before}"
    host.evaluate("n => { S.sel = { track: n, index: 1 }; updateStatus(); }", first)
    fields = "() => [!document.getElementById('ilFields').classList.contains('hidden'), document.getElementById('ilIndex').textContent, document.getElementById('ilVel').value]"
    fields_before = host.evaluate(fields)
    assert fields_before[0] is True, "the info line shows Hit, Time and Velocity of the selected hit"
    move_daw_track(host)
    settle(host)
    after = strips(host)
    assert sorted(after) == sorted(before), f"the header keeps its three icons after a move: {after}"
    assert host.evaluate("() => [S.sel && S.sel.track, S.sel && S.sel.index]") == [first, 1], "the selected hit is still selected"
    assert host.evaluate(fields) == fields_before, "the info line still shows the hit"
    arm(host)
    res = audit(host)
    assert res["checked"] >= 8 and res["findings"] == [], describe(res)
    # a hit that is gone is not selected again
    host.evaluate("n => { S.sel = { track: n, index: 1 }; }", first)
    host.evaluate("""async n => { const g = B.events.bind(B); B.events = async (sid, name) => name === n ? (d => ({ ...d, events: d.events.slice(0, 1) }))(await g(sid, name)) : g(sid, name); await loadProject(); B.events = g; }""", first)
    assert host.evaluate("() => S.sel") is None
    # the form follows the box: a wider header gives three icons back, a narrower one takes them (no repaint is asked for)
    host.evaluate("() => document.documentElement.style.setProperty('--thead-w', '230px')")
    host.evaluate("() => { const t = document.querySelector('.thead'); void t.offsetWidth; }")
    host.wait_for_function("() => [...document.querySelectorAll('#lanesScroll .tdel')].every(s => s.querySelectorAll('.dlvH').length === 3)")
    host.evaluate("() => document.documentElement.style.setProperty('--thead-w', '100px')")
    host.wait_for_function("() => [...document.querySelectorAll('#lanesScroll .tdel')].every(s => s.classList.contains('collapsed'))")
    host.evaluate("() => document.documentElement.style.removeProperty('--thead-w')")


@pytest.mark.parametrize("width", [640, 800, 1000, 1400])
def test_layout_audit_with_and_without_the_drop_hint_and_after_a_move(host, width):
    """#835 and #836: no text cut or covered at four widths, with the hint, without it, and after a DAW track moved."""
    host.set_viewport_size({"width": width, "height": 700})
    give(host, payload())
    settle(host)
    arm(host)
    res = audit(host)
    assert res["checked"] >= 8 and res["findings"] == [], describe(res)
    host.evaluate("() => DLV.banner(true)")
    host.wait_for_selector("#dlvDrop", state="visible")
    arm(host)
    res = audit(host)
    assert res["checked"] >= 8 and res["findings"] == [], f"with the hint: {describe(res)}"
    host.evaluate("() => DLV.banner(false)")
    move_daw_track(host)
    settle(host)
    arm(host)
    res = audit(host)
    assert res["checked"] >= 8 and res["findings"] == [], f"after the move: {describe(res)}"


def handle_rows(page):
    """The DOM rows that show handles: the track names, in page order."""
    return page.evaluate("""() => [...document.querySelectorAll('#lanesScroll .track')]
        .filter(r => !r.classList.contains('hostMerged') && r.querySelector('.tdel .dlvH')).map(r => r.dataset.name)""")


def shared_rows(gen, second):
    """Two DAW tracks: "Drums" holds the sources 1 and 2, "Toms" holds `second`. A source is the home of one DAW track only."""
    clip = lambda n, s: {"src": n, "a": 0.0, "b": 3.0, "s": s, "k": 1.0}
    a, b = FOUR[0][0], FOUR[1][0]
    return {"gen": gen, "rows": [{"id": "q1", "name": "Drums", "srcs": [a, b], "clips": [clip(a, 0.0), clip(b, 4.0)]},
                                 {"id": "q2", "name": "Toms", "srcs": second, "clips": [clip(n, 8.0 + 4 * i) for i, n in enumerate(second)]}]}


def test_a_clip_copy_that_gives_a_daw_track_a_new_home_row_gives_that_row_the_handles(host):
    """#940: the row ids stay, and the plugin sends only plugin-regions and plugin-deliver (no reload of the project)."""
    a, b = FOUR[0][0], FOUR[1][0]

    def files(gen, second):
        p = payload(gen=gen)
        p["rows"] = [{**p["rows"][0], "srcs": [a, b]}, {**p["rows"][1], "srcs": second}]
        return p

    host.evaluate("p => HT.take(p)", shared_rows(10, [a]))   # "Toms" holds only the home of "Drums": it has no row of its own
    give(host, files(1, [a]))
    assert b not in handle_rows(host) and a in handle_rows(host)
    host.evaluate("p => HT.take(p)", shared_rows(11, [a, b]))   # a clip of source 2 is copied to "Toms": source 2 is its home
    give(host, files(2, [a, b]))
    assert [n for n in (a, b) if n in handle_rows(host)] == [a, b], "each of the two DAW tracks has its handles"
    assert host.evaluate("n => DLV.rowFor(n).id", b) == "q2"


def test_the_handles_follow_the_files_of_a_daw_track_when_the_page_has_no_song_rows(host):
    """#940: the same row ids with other audio files are painted again."""
    host.evaluate("() => { HT.rows = []; HT.rebuild(); HT.paint(); }")
    a, b = FOUR[0][0], FOUR[1][0]
    p = payload()
    p["rows"] = [{**p["rows"][0], "srcs": [a]}]
    give(host, p)
    assert handle_rows(host) == [a]
    give(host, {**p, "gen": 2, "rows": [{**p["rows"][0], "srcs": [b]}]})
    assert handle_rows(host) == [b]
