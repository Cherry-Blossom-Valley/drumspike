"""#657: the page menu in a DAW is short (the review of the menu at 1600 x 420 px).

Findings: the group View had 39 rows (three panel heights of scroll); the sub-groups were flat lists under a heading; the rows
after the last sub-group looked like members of it; three items were always off (Set Bar 1 at Playhead, Set Bar 1 at Audio
Start, Set Marker at Selection); two menus had one item each. Each test below names one Wanted line of the ticket and prints
its count; a count of 0 fails it. The page without a host and the command table do not change (the twin tests)."""
import pytest

from app_support import open_project
from test_host_menu import group, item, open_menu, reveal
from test_host_page import FOUR, host_open

FOLDS_OF_VIEW = ["Waveform Zoom", "Zoom Presets", "Track Height", "Main Counter", "Tab Moves To"]


@pytest.fixture
def low(host_app, make_project):
    """The strip of a DAW: 1600 x 420 px, a project open."""
    host_app.set_viewport_size({"width": 1600, "height": 420})
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.wait_for_function("() => document.body.classList.contains('hostLow') || innerHeight === 420")
    yield host_app
    host_app.evaluate("() => { setTrackHeight('medium'); }")


def heights(page):
    """For every menu: the scroll height of the panel with all folds closed, and with each fold open; with the max height the panel gets at this window."""
    return page.evaluate("""() => { const out = []; const p = document.querySelector('#hostMenu');
      for (const g of DSHostMenu.model().filter(g => !g.direct)) {
        hmRender(g.name);
        out.push({ group: g.name, closed: p.scrollHeight, client: parseFloat(p.style.maxHeight), rows: p.querySelectorAll('[role^=menuitem]').length, opened: [] });
        for (const f of p.querySelectorAll('.hmFold')) { hmFoldToggle(f, true); out.at(-1).opened.push([f.dataset.sub, p.scrollHeight]); hmFoldToggle(f, false); }
      }
      hmRender(null); return out; }""")


def test_a_sub_group_is_one_row_that_opens_its_items_and_no_menu_is_over_one_and_a_half_panel_heights(low):
    """Wanted 1: Waveform Zoom, Zoom Presets, Track Height, Main Counter, Tab Moves To (and Nudge Value, Follow Playhead, Follow
    Hits Of) are fold rows; closed, their items are not on screen; open one at a time. No menu, closed or with any one fold open,
    needs more than 1.5 panel heights at 420 px (View had 3.3)."""
    open_menu(low)
    group(low, "View")
    folds = low.evaluate("() => [...document.querySelectorAll('#hostMenu .hmFold')].map(e => e.dataset.sub)")
    assert folds == FOLDS_OF_VIEW, folds
    assert low.evaluate("() => document.querySelectorAll('#hostMenu .hmHead').length") == 0   # no flat list under a heading
    assert low.evaluate("() => [...document.querySelectorAll('#hostMenu .hmFoldBody')].every(b => b.hidden)") is True
    assert low.locator('#hostMenu [data-cmd="height_large"]').is_visible() is False
    low.click('#hostMenu .hmFold[data-sub="Track Height"]')
    assert low.locator('#hostMenu [data-cmd="height_large"]').is_visible() is True
    assert low.get_attribute('#hostMenu .hmFold[data-sub="Track Height"]', "aria-expanded") == "true"
    low.click('#hostMenu .hmFold[data-sub="Main Counter"]')   # one fold at a time
    assert low.locator('#hostMenu [data-cmd="height_large"]').is_visible() is False
    assert low.locator('#hostMenu [data-cmd="counter_samples"]').is_visible() is True
    low.click('#hostMenu .hmFold[data-sub="Main Counter"]')   # the same row closes it again
    assert low.locator('#hostMenu [data-cmd="counter_samples"]').is_visible() is False
    low.keyboard.press("Escape"); low.keyboard.press("Escape")
    open_menu(low)   # the panel must be on screen, or every height reads 0
    hs = heights(low)
    low.keyboard.press("Escape")
    assert hs[0]["client"] > 100, hs[0]
    n_folds = sum(len(h["opened"]) for h in hs)
    worst = max([h["closed"] for h in hs] + [v for h in hs for _n, v in h["opened"]])
    print(f"hostmenu: {len(hs)} menus, {n_folds} folds, worst {worst} px of a panel of {hs[0]['client']} px")
    assert n_folds >= 8 and len(hs) >= 6
    for h in hs:
        for _n, v in [("closed", h["closed"])] + h["opened"]:
            assert v <= 1.5 * h["client"], (h["group"], _n, v, h["client"])


def test_the_rows_after_the_last_sub_group_stand_apart(low):
    """Wanted 2: the first row of View after Tab Moves To (Tempo Ruler) has its own rule; no plain row is in a fold; the rows
    that follow a sub-group in any menu are marked, and the rows of a fold are indented members of it."""
    open_menu(low)
    group(low, "View")
    got = low.evaluate("""() => { const p = document.querySelector('#hostMenu'), kids = [...p.children], i = kids.findIndex(e => e.dataset.sub === 'Tab Moves To');
      const after = kids[i + 2];   // the fold row, its body, then the first plain row
      return { after: after && after.dataset.cmd, apart: after && after.classList.contains('hmApart'),
        plainInFold: [...p.querySelectorAll('.hmFoldBody > :not(.hmSub)')].length,
        subOutside: [...p.querySelectorAll(':scope > .hmSub')].length,
        marked: p.querySelectorAll('.hmApart').length, rule: after && getComputedStyle(after).borderTopWidth }; }""")
    print(f"hostmenu apart: {got}")
    assert got["after"] == "ruler_tempo" and got["apart"] is True and got["rule"] == "1px", got
    assert got["plainInFold"] == 0 and got["subOutside"] == 0 and got["marked"] >= 1, got
    # a plain row before the first fold is not marked (it does not follow a sub-group)
    first = low.evaluate("() => { const e = document.querySelector('#hostMenu > [data-cmd]'); return e.classList.contains('hmApart'); }")
    assert first is False


def test_the_dead_items_are_absent_in_a_daw_and_the_marker_items_follow_the_markers_of_the_page(low):
    """Wanted 3: Set Bar 1 at Playhead, Set Bar 1 at Audio Start and Set Marker at Selection are not in the panel (model and
    screen). Finding about markers: a project made in a DAW has no marker and none can be set (Set Marker is inert, #555), so
    Next Marker, Previous Marker and the Markers Ruler are absent; a project that came with markers shows the ruler, so its
    toggle stays; the jumps stay absent while the song time is on (they only say that the DAW owns the markers)."""
    ids = low.evaluate("() => DSHostMenu.model().flatMap(g => g.items.map(i => i.id))")
    on_screen = []
    open_menu(low)
    for g in low.evaluate("() => DSHostMenu.model().filter(g => !g.direct).map(g => g.name)"):
        group(low, g)
        on_screen += low.evaluate("() => [...document.querySelectorAll('#hostMenu [data-cmd]')].map(e => e.dataset.cmd)")
        low.keyboard.press("Escape")
    gone = ["set_bar1", "set_bar1_audio", "markers_set", "marker_next", "marker_prev", "ruler_markers"]
    print(f"hostmenu: {len(ids)} items in the model, {len(on_screen)} on screen, absent: {[i for i in gone if i not in ids]}")
    assert len(ids) > 40 and len(on_screen) > 40
    for i in gone:
        assert i not in ids and i not in on_screen, i
    assert low.evaluate("() => [MK.list.length, TM.vis.markers]") == [0, False]   # the page shows no marker: nothing to jump to, no ruler
    # the table and the audit keep the commands (the macOS menu and the keys do not change)
    assert low.evaluate("() => DSKeys.COMMANDS.filter(c => c.menu).map(c => c.id).filter(i => ['set_bar1','set_bar1_audio','markers_set','marker_next','marker_prev','ruler_markers'].includes(i))").__len__() == 6
    assert low.evaluate("() => DSHostMenu.audit()") == {"missing": [], "both": [], "stale": [], "unhandled": [], "noCheck": []}
    # a project with markers: the ruler shows, so its toggle is in the panel; the jumps are inert while the song time is on
    low.evaluate("() => { MK.list = [{ t: 1.0 }]; MK.items = mkItems(); }")
    song = low.evaluate("() => HT.on()")
    ids2 = low.evaluate("() => DSHostMenu.model().flatMap(g => g.items.map(i => i.id))")
    print(f"hostmenu markers: with one marker, song time {song}: ruler_markers {'ruler_markers' in ids2}, next {'marker_next' in ids2}")
    assert "ruler_markers" in ids2 and "markers_set" not in ids2
    assert ("marker_next" in ids2) is (not song)
    assert low.evaluate("() => DSHostMenu.audit()") == {"missing": [], "both": [], "stale": [], "unhandled": [], "noCheck": []}
    low.evaluate("() => { MK.list = []; MK.items = mkItems(); }")


def test_settings_and_export_are_rows_of_the_first_level(low):
    """Wanted 4: the menus Drum Spike and File had one item each. They are the rows Settings and Export of the first level
    (no data-group for them); a menu of more than one item stays a menu; the rows work from the first level."""
    open_menu(low)
    top = low.evaluate("() => [...document.querySelectorAll('#hostMenu > *')].map(e => e.dataset.cmd || e.dataset.group)")
    print(f"hostmenu first level: {top}")
    assert top[:2] == ["settings", "export"] and "Drum Spike" not in top and "File" not in top and "View" in top and "Edit" in top
    assert low.evaluate("() => DSHostMenu.model().filter(g => g.direct).map(g => g.name)") == ["Drum Spike", "File"]
    low.click('#hostMenu [data-cmd="export"]')
    low.wait_for_selector("#exportModal:not(.hidden)")
    low.evaluate("() => exCancel()")
    low.wait_for_selector("#exportModal.hidden", state="attached")
    open_menu(low)
    low.click('#hostMenu [data-cmd="settings"]')
    low.wait_for_selector("#settingsModal:not(.hidden)")
    low.click("#settingsDone")
    low.wait_for_selector("#settingsModal.hidden", state="attached")


def test_keys_focus_order_escape_and_check_marks_keep_their_rules_with_folds(low):
    """Wanted 5: Right on a fold opens it and enters it; Left closes it and puts the focus on its row; a closed fold's items are no
    stop of Up, Down, Home or End; Escape goes back and then closes; a check mark inside a fold follows the state; the page sees no key."""
    state = low.evaluate("() => [S.view.t0, S.view.t1, PH.v, S.playing]")
    low.focus("#hostMenuBtn")
    low.keyboard.press("Enter")
    for _ in range(3):
        low.keyboard.press("ArrowDown")
    assert low.evaluate("() => document.activeElement.dataset.group") == "View"
    low.keyboard.press("ArrowRight")
    stops = low.evaluate("() => [...document.querySelectorAll('#hostMenu [role^=menuitem]')].filter(e => !e.closest('[hidden]') && e.getAttribute('aria-disabled') !== 'true').length")
    total = low.evaluate("() => document.querySelectorAll('#hostMenu [role^=menuitem]').length")
    print(f"hostmenu keys: {stops} stops of {total} rows with every fold closed")
    assert stops < total and stops > 5
    # walk down to the fold Track Height with Down
    for _ in range(40):
        if low.evaluate("() => document.activeElement.dataset.sub") == "Track Height":
            break
        low.keyboard.press("ArrowDown")
    assert low.evaluate("() => document.activeElement.dataset.sub") == "Track Height"
    low.keyboard.press("ArrowRight")   # opens and enters
    assert low.evaluate("() => [document.activeElement.dataset.cmd, document.querySelector('#hostMenu .hmFold[data-sub=\"Track Height\"]').getAttribute('aria-expanded')]") == ["height_taller", "true"]
    # the check mark of a fold item follows the state
    th = low.evaluate("() => S.trackHeight")
    assert low.evaluate("t => document.querySelector(`#hostMenu [data-cmd=height_${t}] .hmMark`).textContent", th) == "✓"
    assert low.evaluate("t => [...document.querySelectorAll('#hostMenu .hmFold[data-sub=\\'Track Height\\'] + .hmFoldBody .hmMark')].filter(e => e.textContent).length") == 1
    low.keyboard.press("ArrowLeft")   # closes the fold, the focus on its row
    assert low.evaluate("() => [document.activeElement.dataset.sub, document.activeElement.getAttribute('aria-expanded')]") == ["Track Height", "false"]
    low.keyboard.press("ArrowLeft")   # no fold open: goes back one level, the focus on View
    assert low.evaluate("() => [document.querySelector('#hostMenu').dataset.level, document.activeElement.dataset.group]") == ["0", "View"]
    low.keyboard.press("ArrowRight")
    low.keyboard.press("End")
    last = low.evaluate("() => document.activeElement.dataset.cmd")
    assert last and low.evaluate("() => !document.activeElement.closest('[hidden]')")   # End stops on the last visible row
    low.keyboard.press("Escape")
    assert low.evaluate("() => document.querySelector('#hostMenu').dataset.level") == "0"
    low.keyboard.press("Escape")
    assert low.evaluate("() => [DSHostMenu.isOpen(), document.activeElement.id]") == [False, "hostMenuBtn"]
    assert low.evaluate("() => [S.view.t0, S.view.t1, PH.v, S.playing]") == state
    # Enter on a fold row toggles it, Space too
    open_menu(low); group(low, "View")
    low.focus('#hostMenu .hmFold[data-sub="Main Counter"]')
    low.keyboard.press("Enter")
    assert low.get_attribute('#hostMenu .hmFold[data-sub="Main Counter"]', "aria-expanded") == "true"
    low.keyboard.press("Space")
    assert low.get_attribute('#hostMenu .hmFold[data-sub="Main Counter"]', "aria-expanded") == "false"
    low.keyboard.press("Escape"); low.keyboard.press("Escape")


def test_the_standalone_page_and_the_command_table_do_not_change(app, make_project):
    """Wanted 6 (the twin): with the mode off nothing of the rules applies: no hidden item, no direct menu, the table and the app menu
    ids hold set_bar1, set_bar1_audio, markers_set, marker_next, marker_prev and ruler_markers, and no button or panel exists."""
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    got = app.evaluate("""() => { const model = DSHostMenu.model(), ids = model.flatMap(g => g.items.map(i => i.id));
      return { btn: !!document.getElementById('hostMenuBtn'), panel: !!document.getElementById('hostMenu'),
        hidden: DSKeys.COMMANDS.filter(c => c.menu && hostMenuHidden(c.id)).length, direct: model.filter(g => g.direct).length,
        has: ['set_bar1', 'set_bar1_audio', 'markers_set', 'marker_next', 'marker_prev', 'ruler_markers'].filter(i => ids.includes(i)).length,
        owned: DSKeys.COMMANDS.filter(c => c.menu && hostOwned(c.id)).length }; }""")
    print(f"standalone twin: {got}")
    assert got == {"btn": False, "panel": False, "hidden": 0, "direct": 0, "has": 6, "owned": 0}
