"""#689 (owner order): no label or text is cut off, and no text overlaps another control, in any state and size.

tests/e2e_app/layout_audit.py is one page-side audit (see its docstring): every visible element with text, and every control, is
checked for CUT (text wider or higher than the box that clips it, text that leaves a clipping parent or the window, an ellipsis with no
title that holds the full text) and for OVERLAP (two texts or controls that cut each other by more than 1 px in one layer).

Part 1 shows that the audit fires: a planted cut label, an ellipsis with and without a title, a text that leaves its clipping parent
and the window, an overlap, and the cases that must stay quiet (a popover on top, a dialog over the page, the short allow-list).
A check that cannot fire proves nothing.

Part 2 runs it in the states of the page: standalone (empty start screen, project, Inspector with every fold open, Settings, Export,
the keys help, the review counter, a box selection) at 1280x800 and 1024x640, and the host mode (rows with the role ring, the ready line,
the drop hint, the Inspector, the delivery handles, the menu panel) at 1280x800, 1024x640, 900x400 and 640x360. The projects have long
real-world names: a track "Snare Bottom SM57 take 12 comp" and a project name of 60 characters. One screenshot per state and size goes to
out-shots/layout/ for the coordinator."""
import os
import re
from pathlib import Path

import pytest

from app_support import ROOT, invoke, menu, open_export, open_project
from helpers import synth_track, write_wav
import layout_audit
from layout_audit import arm, audit, describe
from test_box_selection import BOX, box_over, drag_box
from test_host_deliver import S_OFF, S_PREP, S_READY, err
from test_host_firstopen import payload as states, row, give as give_states
from test_host_page import host_open, named_rows
from test_menus import empty_page
from test_follow_strip import IDLE

SHOTS = Path(os.environ.get("DRUMSPIKE_LAYOUT_SHOTS") or ROOT / "out-shots" / "layout")

LONG_TRACK = "Snare Bottom SM57 take 12 comp"
LONG_PROJECT = "Drum Tracking Take 12 Comp Of The Long Song Name Final Mix 2"   # 60 characters
assert len(LONG_PROJECT) == 60
LONG_NAMES = ["Kick In", LONG_TRACK, "Tom 1", "Overhead L"]
KICK = [1.0, 2.0, 3.0, 6.0]
SNARE = [1.5, 2.5, 5.0]
STANDALONE_SIZES = [(1280, 800), (1024, 640)]
HOST_SIZES = [(1280, 800), (1024, 640), (900, 400), (640, 360)]


def ids(sizes):
    return [f"{w}x{h}" for w, h in sizes]


def long_project(make_project, tmp_path, hits=True):
    """A copied project with a 60-character name and a track with a long name; every track has stored hits."""
    mod = make_project.builder
    src = tmp_path / "long-src"
    src.mkdir(exist_ok=True)
    spec = []
    for name, role, note in (("Kick In", "kick", 36), (LONG_TRACK, "snare", 38), ("Tom 1", "tom", 48), ("Overhead L", "cymbal", 49)):
        x, _ = synth_track([0.5, 1.5, 2.5], 8.0)
        events = [{"t": t, "v": 100, "id": f"{name[0]}{i}"} for i, t in enumerate(KICK if role == "kick" else SNARE)] if hits else []
        spec.append((name, write_wav(src / f"{name}.wav", x), role, note, events))
    return Path(mod.build_project(tmp_path / "long-projects", LONG_PROJECT, spec, "copied"))


def settle(page):
    page.wait_for_function("() => !FR.raf && FR.flags === 0")
    page.wait_for_timeout(150)


def size(page, wh):
    page.set_viewport_size({"width": wh[0], "height": wh[1]})
    page.wait_for_timeout(150)


def check(page, state, wh, root=None, extra=""):
    """Audit, keep the screenshot, and fail with every finding. `checked` must be above a floor: an audit that sees nothing proves nothing."""
    SHOTS.mkdir(parents=True, exist_ok=True)
    if root is None:
        arm(page)   # the canvas texts of this state are recorded and audited with the DOM
    res = audit(page, root=root)
    page.screenshot(path=str(SHOTS / f"{state}{extra}-{wh[0]}x{wh[1]}.png"))
    assert res["checked"] >= 8, f"{state}: the audit saw only {res['checked']} items"
    assert res["findings"] == [], f"{state} {wh}:\n{describe(res)}"
    return res


# ======================================================================================= part 1: the audit fires

PLANT = "__plant"


def plant(page, html):
    """A fixed layer on top of the page with the planted markup; the audit runs on this root only."""
    page.evaluate("""h => { document.getElementById('__plant')?.remove(); const d = document.createElement('div'); d.id = '__plant';
      d.style.cssText = 'position:fixed;left:0;top:0;width:500px;height:300px;z-index:99999;background:#fff;color:#000;font:14px sans-serif';
      d.innerHTML = h; document.body.appendChild(d); }""", html)


def kinds(page, **kw):
    res = audit(page, root="#__plant", **kw)
    return res, sorted({f["kind"] for f in res["findings"]})


@pytest.fixture
def lab(app):
    yield app
    app.evaluate("() => document.getElementById('__plant')?.remove()")


def test_the_audit_is_quiet_on_a_clean_layout(lab):
    plant(lab, '<div style="width:200px">A label that fits</div><button style="position:absolute;left:0;top:40px">Fits</button>'
               '<button style="position:absolute;left:100px;top:40px">Also fits</button>')
    res, k = kinds(lab)
    assert res["checked"] >= 3 and res["findings"] == [], describe(res)


def test_a_label_wider_than_its_box_is_a_cut(lab):
    plant(lab, '<div id="c" style="width:40px;overflow:hidden;white-space:nowrap">A label wider than its box</div>')
    res, k = kinds(lab)
    assert k == ["cut"] and "#c" in res["findings"][0]["path"], describe(res)


def test_a_text_higher_than_its_box_is_a_cut(lab):
    plant(lab, '<div style="width:60px;height:16px;overflow:hidden;line-height:16px">Two or three words wrap into more lines</div>')
    assert kinds(lab)[1] == ["cut"]


def test_an_ellipsis_needs_a_title_with_the_full_text(lab):
    plant(lab, '<div style="width:40px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis">A label wider than its box</div>')
    res, k = kinds(lab)
    assert k == ["ellipsis"], describe(res)
    plant(lab, '<div title="A label wider than its box" style="width:40px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis">A label wider than its box</div>')
    res, k = kinds(lab)
    assert res["findings"] == [], "an ellipsis with the full text as its title is fine: " + describe(res)
    plant(lab, '<div title="Other words" style="width:40px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis">A label wider than its box</div>')
    assert kinds(lab)[1] == ["ellipsis"], "a title that does not hold the text does not count"
    plant(lab, '<div title="A label wider than its box" style="width:40px"><span style="display:block;overflow:hidden;white-space:nowrap;text-overflow:ellipsis">A label wider than its box</span></div>')
    assert kinds(lab)[0]["findings"] == [], "the title of an ancestor counts"


def test_a_text_that_leaves_its_clipping_parent_is_a_cut(lab):
    plant(lab, '<div style="width:50px;height:20px;overflow:hidden"><span id="s" style="white-space:nowrap">A long inline label in a short parent</span></div>')
    res, k = kinds(lab)
    assert "cut" in k and any("clippedBy" in f["rects"] for f in res["findings"]), describe(res)


def test_a_control_that_leaves_its_clipping_parent_is_a_cut(lab):
    plant(lab, '<div style="width:60px;height:30px;overflow:hidden"><button style="margin-left:40px">Go on</button></div>')
    assert kinds(lab)[1] == ["cut"]


def test_a_text_that_leaves_the_window_is_a_cut(lab):
    plant(lab, '<div style="position:fixed;left:-30px;top:200px">Half outside the window</div>')
    res, k = kinds(lab)
    assert k == ["cut"] and "viewport" in res["findings"][0]["rects"], describe(res)


def test_an_input_value_wider_than_the_field_is_a_cut_unless_a_title_holds_it(lab):
    plant(lab, '<input style="width:40px" value="A value much wider than the field">')
    assert kinds(lab)[1] == ["cut"]
    plant(lab, '<input style="width:40px" title="A value much wider than the field" value="A value much wider than the field">')
    assert kinds(lab)[0]["findings"] == []


def test_a_select_narrower_than_its_chosen_option_is_a_cut(lab):
    """The Zoom list of the 900 px toolbar showed 'Zoor': the arrow cut the word. A select never scrolls, so its natural width is the measure."""
    plant(lab, '<select style="width:44px"><option>Zoom presets</option></select>')
    assert kinds(lab)[1] == ["cut"]
    plant(lab, '<select><option>Zoom presets</option></select>')
    assert kinds(lab)[0]["findings"] == []

def test_an_ellipsis_with_a_title_inside_a_clipping_parent_is_quiet_and_without_the_title_is_not(lab):
    """The recent list of the start screen: a long folder path ends in an ellipsis in its own box, the row's tooltip holds the path. The text behind
    the element's own clip is not a cut by the parent (the full suite fills the list with long temp paths; a single file run does not)."""
    row = '<div style="width:300px;overflow:hidden"><div style="width:120px" %s><div style="white-space:nowrap;overflow:hidden;text-overflow:ellipsis">/a/very/long/folder/path/that/does/not/fit/in/the/row/Song 1</div></div></div>'
    plant(lab, row % 'title="/a/very/long/folder/path/that/does/not/fit/in/the/row/Song 1"')
    assert kinds(lab)[0]["findings"] == [], describe(kinds(lab)[0])
    plant(lab, row % "")
    assert kinds(lab)[1] == ["ellipsis"]

def test_two_texts_that_cut_each_other_are_an_overlap(lab):
    plant(lab, '<div style="position:absolute;left:10px;top:10px">First label here</div><div style="position:absolute;left:50px;top:12px">Second label</div>')
    res, k = kinds(lab)
    assert k == ["overlap"], describe(res)
    plant(lab, '<button style="position:absolute;left:10px;top:10px;width:80px">Button</button><span style="position:absolute;left:60px;top:12px">Label</span>')
    assert kinds(lab)[1] == ["overlap"], "a control and a text"
    plant(lab, '<div style="position:absolute;left:10px;top:10px">First label here</div><div style="position:absolute;left:10px;top:60px">Second label</div>')
    assert kinds(lab)[0]["findings"] == [], "no shared part: no overlap"
    plant(lab, '<div style="position:absolute;left:10px;top:10px">First label here</div><div style="position:absolute;left:10px;top:10px;margin-left:-1px;width:0.5px;overflow:visible;white-space:nowrap;height:1px"></div>')
    assert kinds(lab)[0]["findings"] == [], "a touch under 1 px is no overlap"


def test_a_parent_and_its_child_are_not_an_overlap_but_two_siblings_in_a_button_are(lab):
    plant(lab, '<button style="position:absolute;left:10px;top:10px">Label <b>bold</b></button>')
    assert kinds(lab)[0]["findings"] == []
    plant(lab, '<button style="position:absolute;left:10px;top:10px;width:90px;white-space:nowrap"><span style="position:absolute;left:0">Icon text</span><span style="position:absolute;left:20px">Label text</span></button>')
    assert kinds(lab)[1] == ["overlap"]


def test_a_popover_over_the_shared_part_makes_it_no_overlap(lab):
    two = '<div style="position:absolute;left:10px;top:10px">First label here</div><div style="position:absolute;left:50px;top:12px">Second label</div>'
    plant(lab, two)
    assert kinds(lab)[1] == ["overlap"]
    plant(lab, two + '<div style="position:absolute;left:30px;top:0;width:60px;height:40px;background:#ccc"></div>')
    assert kinds(lab)[0]["findings"] == [], "an unrelated layer on the shared part: the two are in different layers"


def test_a_text_under_an_open_dialog_is_not_audited(lab):
    plant(lab, '<div style="width:40px;overflow:hidden;white-space:nowrap">A label wider than its box</div>')
    assert kinds(lab)[1] == ["cut"]
    lab.evaluate("() => { const d = document.createElement('div'); d.id = '__cover'; d.style.cssText = 'position:fixed;inset:0;z-index:100000;background:#444'; document.body.appendChild(d); }")
    try:
        res = audit(lab, root="#__plant")
        assert res["findings"] == [] and res["checked"] == 0, "covered by a dialog: not visible"
    finally:
        lab.evaluate("() => document.getElementById('__cover').remove()")


def test_the_allow_list_takes_an_entry_by_selector_and_kind(lab):
    html = '<div class="badge" style="position:absolute;left:10px;top:10px">First label here</div><div style="position:absolute;left:50px;top:12px">Second label</div>'
    plant(lab, html)
    assert kinds(lab)[1] == ["overlap"]
    assert audit(lab, root="#__plant", allow=[(".badge", ["overlap"], "test")])["findings"] == []
    assert audit(lab, root="#__plant", allow=[(".badge", ["cut"], "test")])["findings"] != [], "an entry for another kind does not hide it"
    assert layout_audit.ALLOW == [] or all(len(e) == 3 and e[2] for e in layout_audit.ALLOW), "each entry has a selector, kinds and a reason"


# ======================================================================================= part 2: the states

@pytest.fixture
def plain(app, make_project, tmp_path, request):
    wh = request.param if hasattr(request, "param") else (1280, 800)
    size(app, wh)
    open_project(app, long_project(make_project, tmp_path))
    settle(app)
    app.wh = wh
    yield app


def standalone(sizes=STANDALONE_SIZES):
    return pytest.mark.parametrize("plain", sizes, ids=ids(sizes), indirect=True)


@pytest.fixture
def empty(app, request):
    size(app, request.param)
    empty_page(app)
    app.wh = request.param
    yield app


@pytest.mark.parametrize("empty", STANDALONE_SIZES, ids=ids(STANDALONE_SIZES), indirect=True)
def test_the_empty_start_screen(empty):
    check(empty, "standalone-empty", empty.wh)


@standalone()
def test_a_project_with_long_names(plain):
    assert LONG_TRACK in plain.evaluate("() => S.order")
    check(plain, "standalone-project", plain.wh)


@standalone()
def test_the_inspector_with_every_fold_open_and_advanced(plain):
    plain.evaluate("""n => { setInspector(true, false); for (const k of INS_SEC_ORDER) INSSEC.open[k] = true; setSelTrack(n); syncInspector(true); insSecApply(); }""", LONG_TRACK)
    settle(plain)
    assert plain.evaluate("() => INSSEC.open.advanced") is True and plain.locator("#inspector .insSec[data-sec='advanced'] .insSecBody").is_visible()
    check(plain, "standalone-inspector-open", plain.wh)
    plain.evaluate("() => { const i = document.getElementById('inspector'); i.scrollTop = i.scrollHeight; }")
    plain.wait_for_timeout(100)
    check(plain, "standalone-inspector-open-bottom", plain.wh)   # the part below the fold, after the scroll


@standalone()
def test_the_settings_dialog_in_every_category(plain):
    menu(plain, "settings")
    plain.wait_for_function("() => !document.querySelector('#settingsModal').classList.contains('hidden')")
    cats = plain.evaluate("() => [...document.querySelectorAll('#settingsModal .setCatBtn')].map(b => b.dataset.cat)")
    assert cats == ["sound", "keyboard", "view", "plugins"], cats   # #760
    for cat in cats:
        plain.click(f"#setCat-{cat}")
        plain.wait_for_timeout(100)
        check(plain, f"standalone-settings-{cat}", plain.wh, root="#settingsModal")
    plain.click("#settingsDone")


@standalone()
def test_the_export_dialog(plain):
    open_export(plain)
    plain.wait_for_timeout(200)
    check(plain, "standalone-export", plain.wh, root="#exportModal")


@standalone()
def test_the_keys_help_panel(plain):
    menu(plain, "shortcuts")
    plain.wait_for_function("() => !document.querySelector('#helpModal').classList.contains('hidden')")
    plain.wait_for_function("() => document.querySelectorAll('#helpBox kbd, #helpBox tr').length > 5")
    check(plain, "standalone-keys-help", plain.wh, root="#helpModal")


@standalone()
def test_every_other_dialog(plain):
    """Each dialog of index.html is shown with its static content and audited: the rest of the dialogs have no state of their own to set up."""
    done = []
    for mid in plain.evaluate("() => [...document.querySelectorAll('.modal')].map(m => m.id).filter(i => !['settingsModal', 'exportModal', 'helpModal'].includes(i))"):
        plain.evaluate("id => { document.querySelectorAll('.modal').forEach(m => m.classList.add('hidden')); document.getElementById(id).classList.remove('hidden'); }", mid)
        plain.wait_for_timeout(80)
        res = audit(plain, root=f"#{mid}")
        SHOTS.mkdir(parents=True, exist_ok=True)
        plain.screenshot(path=str(SHOTS / f"standalone-{mid}-{plain.wh[0]}x{plain.wh[1]}.png"))
        assert res["findings"] == [], f"{mid} {plain.wh}:\n{describe(res)}"
        done.append(mid)
    assert len(done) >= 8, done


@standalone()
def test_the_review_counter_in_the_status_bar(plain):
    plain.evaluate("""() => { RQ.timer = -1; const e = document.getElementById('stReview'); e.classList.remove('hidden'); e.textContent = '12 / 12'; }""")
    assert plain.locator("#stReview").is_visible()
    check(plain, "standalone-review-pill", plain.wh)
    plain.evaluate("() => { document.getElementById('stReview').textContent = '3 / 128'; }")   # #762: a finished review hides the counter, so the long form is the open one
    check(plain, "standalone-review-pill-long", plain.wh)


@standalone()
def test_a_box_selection(plain):
    plain.evaluate("() => { S.playhead = 0.1; setView(0, 8); }")
    plain.wait_for_function(IDLE)
    drag_box(plain, *box_over(plain, first="Kick In", last=LONG_TRACK))
    text = plain.inner_text("#stSel")
    assert "hits on" in text, text
    check(plain, "standalone-box-selection", plain.wh)


@standalone()
def test_a_selected_hit_and_the_info_line(plain):
    plain.evaluate("() => { setView(0, 8); }")
    plain.keyboard.press("Tab")
    plain.wait_for_function("() => !!S.sel")
    settle(plain)
    check(plain, "standalone-selected-hit", plain.wh)


# ---------------------------------------------------------------------------------------- host mode

@pytest.fixture
def host(host_app, make_project, tmp_path, request):
    wh = request.param
    size(host_app, wh)
    host_open(host_app, long_project(make_project, tmp_path))
    host_app.evaluate("() => { document.getElementById('hostIntro')?.remove(); setTrackHeight('large'); }")
    settle(host_app)
    host_app.wh = wh
    yield host_app


def hosted(fn):
    return pytest.mark.parametrize("host", HOST_SIZES, ids=ids(HOST_SIZES), indirect=True)(fn)


def rows_payload(gen=1):
    a, b, c, d = LONG_NAMES
    return {"gen": gen, "song_end": 12.0, "gone": [], "rows": [
        {"id": "q1", "name": "Drums", "srcs": [a, b], "clips": [
            {"src": a, "a": 0.0, "b": 3.0, "s": 0.0, "k": 1.0}, {"src": b, "a": 1.0, "b": 3.0, "s": 10.0, "k": 1.0}]},
        {"id": "q2", "name": "Toms", "srcs": [c], "clips": [{"src": c, "a": 0.0, "b": 3.0, "s": 4.0, "k": 1.0}]},
        {"id": "s3", "name": d, "srcs": [d], "clips": [{"src": d, "a": 0.0, "b": 6.0, "s": 0.0, "k": 1.0}]}]}


def deliver_payload(gen=1, midi=S_READY, spike=S_OFF, audio=S_OFF, merged=S_READY):
    ids_ = [("q1", "Drums"), ("q2", "Toms"), ("s3", LONG_NAMES[3])]
    srcs = {"q1": LONG_NAMES[:2], "q2": [LONG_NAMES[2]], "s3": [LONG_NAMES[3]]}
    return {"gen": gen, "rows": [{"id": i, "name": n, "srcs": srcs[i], "midi": midi, "spike": spike, "audio": audio} for i, n in ids_],
            "merged": merged, "used": {"spike": False, "audio": False}, "hint": "Drop at the start of the session, not at the clip"}


def role_open(page, names):
    page.evaluate("""names => { const real = B.tracks.__real || B.tracks; B.tracks.__real = real;
      B.tracks = Object.assign(async sid => { const r = await real(sid); for (const [n, t] of Object.entries(r.tracks)) t.role_open = names.includes(n); return r; }, { __real: real }); }""", names)


@hosted
def test_host_track_rows_with_the_role_ring_and_long_names(host):
    host.evaluate("p => { HT.take(p); }", rows_payload())
    role_open(host, [LONG_TRACK, "Overhead L"])
    host.evaluate("() => refreshTrackMeta()")
    host.wait_for_function("() => document.querySelector('#lanesScroll .thead .roleOpen')")
    settle(host)
    check(host, "host-rows-role-ring", host.wh)
    host.evaluate("() => { if (B.tracks.__real) B.tracks = B.tracks.__real; }")


@hosted
def test_host_rows_one_for_each_project_track(host):
    check(host, "host-rows-plain", host.wh)


@hosted
def test_host_the_clip_borders_and_name_tags_are_quiet_at_every_size(host):
    # #723: the clips of the rows draw their borders and (when the payload carries the region name) their name
    # tags; the audit must stay quiet with them on the lane at every host size. On main there are no tags.
    host.evaluate("p => { HT.take(p); }", named_rows())
    settle(host)
    check(host, "host-clip-frames", host.wh)


@hosted
def test_host_a_row_with_the_daw_colour_and_a_long_clip_name_is_quiet_at_every_size(host):
    # #725: the DAW track colour is a small mark in the row head, left of a long DAW track name; the clip carries a long region name.
    # No label may be cut or overlap a control, at every host size.
    a, b, c, d = LONG_NAMES
    long_row = "Drum Overheads and Room Mics Stereo Bus With A Very Long DAW Track Name"
    long_clip = "Chorus take 12 comp region with a very long name so that the name tag of the clip is cut with an ellipsis"
    host.evaluate("p => { HT.take(p); }", {"gen": 1, "song_end": 12.0, "gone": [], "rows": [
        {"id": "q1", "name": long_row, "colour": "#e8553d", "srcs": [a, b], "clips": [
            {"src": a, "a": 0.0, "b": 3.0, "s": 0.0, "k": 1.0, "name": long_clip}, {"src": b, "a": 1.0, "b": 3.0, "s": 10.0, "k": 1.0, "name": "Fill"}]},
        {"id": "q2", "name": "Toms", "colour": "#3d8be8", "srcs": [c], "clips": [{"src": c, "a": 0.0, "b": 3.0, "s": 4.0, "k": 1.0}]},
        {"id": "s3", "name": d, "srcs": [d], "clips": [{"src": d, "a": 0.0, "b": 6.0, "s": 0.0, "k": 1.0}]}]})
    settle(host)
    marks = host.evaluate("() => [...document.querySelectorAll('#lanesScroll .track:not(.hostMerged)')].map(r => [r.dataset.name, !!r.querySelector('.tname .dawColour')])")
    assert marks == [[a, True], [c, True], [d, False]], marks
    check(host, "host-daw-colour", host.wh)


@hosted
def test_host_the_ready_line_and_the_strips(host):
    host.evaluate("""() => { window.__retries = []; B.hostStates = async () => null; B.hostRetry = async ids => ({ ok: true, started: ids, refused: [] }); HST.init(); HST.fadeMs = 600000; }""")
    n1, n2 = LONG_NAMES[0], LONG_NAMES[1]
    rows = [row("q1", n1, "done", f"{n1}: 12 hits", [n1], hits=12), row("q2", n2, "done", f"{n2}: 12 hits", [n2], hits=12)]
    give_states(host, states(rows, "done", "All 2 tracks are ready: 24 hits."))
    check(host, "host-ready-line", host.wh)
    rows = [row("q1", n1, "failed", f"{n1}: the DAW did not hand over the audio. Press Retry. If it fails again, check the clip in the DAW.", [n1], retry=True),
            row("q2", n2, "reading", f"{n2}: reading the audio", [n2]),
            row("q3", LONG_NAMES[2], "failed", f"{LONG_NAMES[2]}: the DAW gives no audio for this track.", [LONG_NAMES[2]], retry=True)]
    give_states(host, states(rows, "attention", "2 of 3 tracks need attention.", gen=2, attention=2))
    check(host, "host-state-strips", host.wh)
    host.evaluate("() => { HST.st = null; HST.gen = -1; HST.paint(); }")


@hosted
def test_host_the_drop_hint_and_the_delivery_handles(host):
    host.evaluate("p => { HT.take(p); }", rows_payload())
    host.evaluate("""() => { DLV.fault = '';
      B.deliverTake = async items => ({ files: items.map((it, i) => '/x/' + it.row + '_' + it.kind + i) }); B.deliverWant = async kind => null; DLV.init(); }""")
    host.evaluate("p => DLV.take(p)", deliver_payload())
    host.evaluate("() => DLV.banner(true)")
    host.wait_for_selector("#dlvDrop", state="visible")
    settle(host)
    check(host, "host-drop-hint", host.wh)
    host.evaluate("() => DLV.banner(false)")
    host.evaluate("p => DLV.take(p)", deliver_payload(gen=2, midi=S_READY, spike=S_PREP, audio=err("the audio of the DAW is not ready yet")))
    settle(host)
    check(host, "host-deliver-handles", host.wh)
    host.evaluate("() => { DLV.st = null; DLV.paint(); }")


@hosted
def test_host_the_status_line_note_has_no_leading_separator(host):
    """#704 finding 1: the note of the status line began with a dot although no text stood before it (#stSel is empty in a DAW)."""
    host.evaluate("p => { HT.take(p); }", rows_payload())
    host.wait_for_selector("#hostOutsideNote")
    settle(host)
    note = host.evaluate("""() => { const e = document.getElementById('hostOutsideNote'); return { text: e.textContent, before: getComputedStyle(e, '::before').content }; }""")
    assert not note["text"].strip().startswith("·"), note
    assert note["before"] in ("none", "normal", '""'), note   # nothing visible stands before it: no separator
    check(host, "host-status-note", host.wh)
    # the planted case: a visible text before the note makes the separator show (the rule can fire)
    host.evaluate("() => { const s = document.getElementById('stSel'); s.textContent = 'Kick In'; s.classList.add('live'); }")
    assert "·" in host.evaluate("() => getComputedStyle(document.getElementById('hostOutsideNote'), '::before').content")
    host.evaluate("() => { const s = document.getElementById('stSel'); s.classList.remove('live'); }")


@hosted
def test_host_the_inspector_with_every_fold_open(host):
    host.evaluate("""n => { setInspector(true, false); for (const k of INS_SEC_ORDER) INSSEC.open[k] = true; setSelTrack(n); syncInspector(true); insSecApply(); }""", LONG_TRACK)
    settle(host)
    check(host, "host-inspector-open", host.wh)
    host.evaluate("() => { const i = document.getElementById('inspector'); i.scrollTop = i.scrollHeight; }")
    host.wait_for_timeout(100)
    check(host, "host-inspector-open-bottom", host.wh)


@hosted
def test_host_the_inspector_with_the_folds_as_they_are_at_first(host):
    host.evaluate("""n => { localStorage.removeItem('dsg_ins_sec'); INSSEC.open = { ...INS_SEC_DEFAULT }; setInspector(true, false); setSelTrack(n); syncInspector(true); insSecApply(); }""", LONG_TRACK)
    settle(host)
    check(host, "host-inspector-default", host.wh)


@hosted
def test_host_the_menu_panel_and_each_menu(host):
    host.evaluate("() => hostMenuOpen()")
    host.wait_for_selector("#hostMenu:not(.hidden)")
    check(host, "host-menu-top", host.wh, root="#hostMenu")
    names = host.evaluate("() => [...document.querySelectorAll('#hostMenu .hmGroup')].map(b => b.dataset.group)")
    assert len(names) >= 3, names
    for name in names:
        host.evaluate("n => { hmRender(n); document.querySelectorAll('#hostMenu .hmFold').forEach(r => hmFoldToggle(r, true)); }", name)
        host.wait_for_timeout(50)
        res = audit(host, root="#hostMenu")
        SHOTS.mkdir(parents=True, exist_ok=True)
        host.screenshot(path=str(SHOTS / f"host-menu-{name.replace(' ', '_')}-{host.wh[0]}x{host.wh[1]}.png"))
        assert res["checked"] >= 3, name
        assert res["findings"] == [], f"menu {name} {host.wh}:\n{describe(res)}"
    host.evaluate("() => hostMenuClose(false)")


@hosted
def test_host_the_review_counter_and_a_box_selection(host):
    host.evaluate("() => { RQ.timer = -1; const e = document.getElementById('stReview'); e.classList.remove('hidden'); e.textContent = '12 / 12'; }")
    check(host, "host-review-pill", host.wh)
    host.evaluate("() => { document.getElementById('stReview').classList.add('hidden'); S.playhead = 0.1; setView(0, 8); }")
    host.wait_for_function(IDLE)
    try:
        drag_box(host, *box_over(host, first="Kick In", last=LONG_TRACK))
    except Exception:   # a low window shows too few rows for a box over two tracks: the selection of one track still counts
        host.keyboard.press("Tab")
    settle(host)
    check(host, "host-box-selection", host.wh)


# ---------------------------------------------------------------------------------------- the audit fires on the real page

@standalone([(1280, 800)])
def test_the_audit_finds_a_defect_planted_in_the_real_page_and_not_before(plain):
    """The page is clean (the states above), then a label of the page is cut by CSS and two controls are moved onto each other:
    the audit reports both. The page is the page of the app, not a planted block."""
    assert audit(plain)["findings"] == []
    plain.add_style_tag(content=".track .tname { max-width: 30px !important; overflow: hidden !important; text-overflow: clip !important; white-space: nowrap !important; }"
                                ".track .tname * { text-overflow: clip !important; }"   # no ellipsis in the name either: an ellipsis with its tooltip is no cut
                                "#topbar button:nth-of-type(2) { position: relative; left: -12px; }")
    plain.wait_for_timeout(100)
    res = audit(plain)
    got = {f["kind"] for f in res["findings"]}
    assert "cut" in got and any("tname" in f["path"] for f in res["findings"]), describe(res)
    assert "overlap" in got, describe(res)


# ======================================================================================= round 2: canvas text, wrapped rows

CV = "__cv"


def plant_canvas(page, draw_js, css="left:0;top:0;width:300px;height:80px"):
    """A canvas on top of the page with the planted drawing (the hook is installed before it draws); the audit runs on #__plant."""
    layout_audit.hook(page)
    page.evaluate("""([d, css]) => { document.getElementById('__plant')?.remove(); const w = document.createElement('div'); w.id = '__plant';
      w.style.cssText = 'position:fixed;left:0;top:0;width:500px;height:300px;z-index:99999;background:#fff;color:#000;font:14px sans-serif';
      w.innerHTML = '<canvas id="__cv" width="300" height="80" style="position:absolute;' + css + '"></canvas><div id="__dom" style="position:absolute;left:400px;top:10px">DOM text</div>';
      document.body.appendChild(w); const ctx = document.getElementById('__cv').getContext('2d'); ctx.font = '12px sans-serif'; eval(d); }""", [draw_js, css])


def cv_kinds(page):
    res = audit(page, root="#__plant")
    return res, sorted({f["kind"] for f in res["findings"]})


def test_canvas_text_crossed_by_a_line_is_reported_and_a_plate_or_a_clear_place_is_not(lab):
    plant_canvas(lab, "ctx.fillText('127', 20, 40); ctx.strokeStyle = '#000'; ctx.lineWidth = 2; ctx.beginPath(); ctx.moveTo(28, 0); ctx.lineTo(28, 80); ctx.stroke();")
    res, k = cv_kinds(lab)
    assert k == ["canvas-line"] and res["canvas"]["texts"] == 1, describe(res)
    plant_canvas(lab, "ctx.strokeStyle = '#000'; ctx.beginPath(); ctx.moveTo(28, 0); ctx.lineTo(28, 80); ctx.stroke(); ctx.fillStyle = '#eee'; ctx.fillRect(10, 25, 60, 22); ctx.fillStyle = '#000'; ctx.fillText('127', 20, 40);")
    assert cv_kinds(lab)[0]["findings"] == [], "a plate under the text, over the line: the line does not strike the text"
    plant_canvas(lab, "ctx.fillText('127', 60, 40); ctx.beginPath(); ctx.moveTo(28, 0); ctx.lineTo(28, 80); ctx.stroke();")
    res = cv_kinds(lab)[0]
    assert res["findings"] == [] and res["canvas"]["texts"] == 1, "a line beside the text: no finding, and the text was seen"
    plant_canvas(lab, "ctx.fillText('127', 20, 40); ctx.fillRect(0, 0, 300, 80); ctx.fillStyle = '#fff'; ctx.fillText('64', 100, 40);")
    assert cv_kinds(lab)[0]["canvas"]["texts"] == 1, "a full-canvas fill starts a new picture: the old text is gone"


def test_canvas_text_that_leaves_its_canvas_is_reported(lab):
    plant_canvas(lab, "ctx.fillText('Right edge label', 250, 40);")
    res, k = cv_kinds(lab)
    assert k == ["canvas-cut"], describe(res)
    plant_canvas(lab, "ctx.textBaseline = 'top'; ctx.fillText('Top', 20, -4);")
    assert cv_kinds(lab)[1] == ["canvas-cut"]
    plant_canvas(lab, "ctx.fillText('Inside', 20, 40);")
    assert cv_kinds(lab)[0]["findings"] == []


def test_canvas_text_over_canvas_text_or_dom_text_is_reported(lab):
    plant_canvas(lab, "ctx.fillText('First label', 20, 40); ctx.fillText('Second one', 50, 42);")
    res, k = cv_kinds(lab)
    assert k == ["canvas-overlap"] and "First label" in res["findings"][0]["text"], describe(res)
    plant_canvas(lab, "ctx.fillText('First label', 20, 40); ctx.fillText('Second one', 20, 70);")
    assert cv_kinds(lab)[0]["findings"] == []
    plant_canvas(lab, "ctx.fillText('Over the DOM', 20, 22);", css="left:380px;top:0;width:300px;height:80px")
    res, k = cv_kinds(lab)
    assert k == ["canvas-overlap"] and "DOM text" in res["findings"][0]["text"], describe(res)


def test_a_row_that_wraps_to_a_second_line_is_reported(lab):
    row = '<div class="oneline" style="display:flex;flex-wrap:wrap;width:%dpx"><button>First button</button><button>Second button</button><button>Third button</button></div>'
    one = [(".oneline", "planted")]
    plant(lab, row % 600)
    assert audit(lab, root="#__plant", one_line=one)["findings"] == [], "three buttons fit in one line"
    plant(lab, row % 200)
    res = audit(lab, root="#__plant", one_line=one)
    assert [f["kind"] for f in res["findings"]] == ["wrap"], describe(res)
    assert audit(lab, root="#__plant", one_line=one, allow=[(".oneline", ["wrap"], "test")])["findings"] == []


# ---------------------------------------------------------------------------------------- the round 2 findings

def loud(page, lo, hi, cut):
    """The loudness histogram of the selected track drawn with these handles (the state a drag leaves)."""
    page.evaluate("""([lo, hi, cut]) => { const p = HG.p; p.vel_lo_db = lo; p.vel_hi_db = hi; if (cut === null) delete p.vel_cut_db; else p.vel_cut_db = cut; hgDrawLoud(); }""", [lo, hi, cut])


@standalone([(1280, 800)])
def test_the_loudness_handle_labels_stay_inside_the_canvas_clear_of_each_other_the_handles_and_the_curve(plain):
    """Finding 1: the label 127 sat on the curve at the canvas edge and read as struck through. Handles at the ends of their range and close together."""
    plain.evaluate("""n => { setInspector(true, false); for (const k of INS_SEC_ORDER) INSSEC.open[k] = true; setSelTrack(n); syncInspector(true); insSecApply(); }""", LONG_TRACK)
    settle(plain)
    layout_audit.hook(plain)
    lo0, hi0 = plain.evaluate("() => [HG.p.vel_lo_db, HG.p.vel_hi_db]")
    seen = 0
    for lo, hi, cut in [(lo0, hi0, None), (-90, -89, None), (-2, -1, None), (-90, -2, None), (-60, -59, -61), (-40, -6, -45), (-40, -6, -8), (-3, -2, -50), (-12, -11, -13), (-90, 0, -90)]:
        loud(plain, lo, hi, cut)
        res = audit(plain, root="#inspector .hgLoudRow")
        seen += res["canvas"]["texts"]
        bad = [f for f in res["findings"] if f["kind"].startswith("canvas")]
        assert bad == [], f"handles {lo} {hi} cut {cut}:\n{describe(res)}"
    assert seen >= 12, f"the audit saw {seen} canvas texts of the handle labels"
    loud(plain, lo0, hi0, None)


@standalone([(1280, 800)])
def test_the_loudness_label_check_fires_on_the_old_layout(plain):
    """The check of the test above is shown to fire: the old drawing (the label at x + 4 of the handle on a ramp that ends at y 10) is crossed by the line."""
    plain.evaluate("""n => { setInspector(true, false); for (const k of INS_SEC_ORDER) INSSEC.open[k] = true; setSelTrack(n); syncInspector(true); insSecApply(); }""", LONG_TRACK)
    settle(plain)
    layout_audit.hook(plain)
    plain.evaluate("""() => { const c = HG.el.loud, [ctx, W, H] = hgCanvas(c), xc = W - 10;
      ctx.strokeStyle = '#cdd3de'; ctx.lineWidth = 1.5; ctx.beginPath(); ctx.moveTo(6, H - 2); ctx.lineTo(xc, 10); ctx.lineTo(W - 6, 10); ctx.stroke();   // the old ramp and handle
      ctx.strokeStyle = '#4da3ff'; ctx.lineWidth = 2; ctx.beginPath(); ctx.moveTo(xc, 8); ctx.lineTo(xc, H); ctx.stroke();
      ctx.fillStyle = '#7d8593'; ctx.font = '9px sans-serif'; ctx.fillText('127', Math.min(W - 18, xc + 4), 9); }""")
    res = audit(plain, root="#inspector .hgLoudRow")
    assert {f["kind"] for f in res["findings"]} & {"canvas-line", "canvas-cut"}, describe(res)


@standalone([(1280, 800), (1024, 640), (900, 500)])
def test_the_toolbar_stays_one_row_and_loses_no_control(plain):
    """Finding 2: at 1024 px the Feedback button wrapped alone to a second row of the toolbar. One row down to 900 px, every control still shown."""
    wrap = [f for f in audit(plain)["findings"] if f["kind"] == "wrap"]
    assert wrap == [], wrap
    tops = plain.evaluate("() => [...document.querySelectorAll('#topbar > *')].filter(e => e.getClientRects().length && getComputedStyle(e).position !== 'absolute').map(e => Math.round(e.getBoundingClientRect().top))")
    assert max(tops) - min(tops) < 20, tops   # the centred items differ by a few px; a second row is 30 px lower
    for sel in ["#inspectorBtn", "#addTracksBtn", "#analyzeAllBtn", "#exportAllBtn", "#zoomSel", "#snapTgl", "#followBtn", "#clickBtn", "#playBtn", "#stopBtn", "#timeDisplay", "#masterVol", "#feedbackBtn"]:
        assert plain.locator(sel).is_visible(), f"{sel} is hidden at {plain.wh}"
    right = plain.evaluate("() => document.getElementById('feedbackBtn').getBoundingClientRect().right")
    assert right <= plain.wh[0] + 0.5, f"Feedback ends at {right}"
    check(plain, "standalone-toolbar", plain.wh)


@standalone([(1280, 800)])
def test_the_advanced_fold_reads_cleanly_at_its_end(plain):
    """Finding 3: 'no sampler calibration' broke into two lines next to two buttons, and the Mix block had two sliders with no label."""
    plain.evaluate("""n => { setInspector(true, false); for (const k of INS_SEC_ORDER) INSSEC.open[k] = true; setSelTrack(n); syncInspector(true); insSecApply(); }""", LONG_TRACK)
    settle(plain)
    zone = plain.evaluate("""() => { const f = document.querySelector('#inspector .smFile'), b = document.querySelector('#inspector .smBtns'), fr = f.getBoundingClientRect(), br = b.getBoundingClientRect();
      const lines = Math.round(fr.height / parseFloat(getComputedStyle(f).lineHeight || 14)); return { fileBottom: fr.bottom, btnTop: br.top, h: fr.height, text: f.textContent }; }""")
    assert zone["text"] == "no sampler calibration" and zone["h"] < 20, zone   # one line
    assert zone["btnTop"] >= zone["fileBottom"] - 1, "the buttons are below the text"
    assert plain.evaluate("() => document.getElementById('insMixBox')") is None   # #758: level and pan are in the track header only
    plain.evaluate("() => { const i = document.getElementById('inspector'); i.scrollTop = i.scrollHeight; }")
    settle(plain)
    check(plain, "standalone-advanced-end", plain.wh)


@standalone([(1280, 800), (1024, 640)])
def test_the_number_of_the_selected_hit_is_not_struck_through_by_the_next_hit(plain):
    """Finding 1b: the label 1/4 of the selected hit was crossed by the line of a close hit. Two hits 12 px apart, the first selected."""
    sid = plain.evaluate("() => S.sid")
    invoke(plain, "events_set", sid=sid, name="Kick In", events=[{"t": t, "v": 90, "id": f"k{i}"} for i, t in enumerate([1.0, 1.004, 1.5, 1.504, 2.0, 2.003, 3.0, 3.2])])
    plain.evaluate("async () => { await loadProject(); setView(0, 8); }")
    plain.wait_for_function(IDLE)
    plain.keyboard.press("Tab")
    plain.wait_for_function("() => !!S.sel && S.sel.track === 'Kick In' && S.sel.index === 0")
    settle(plain)
    arm(plain)
    res = audit(plain, root="#lanesScroll")
    assert [f for f in res["findings"] if f["kind"] == "canvas-line"] == [], describe(res)
    assert res["canvas"]["texts"] >= 1, "the label of the selected hit was recorded"


@standalone([(1280, 800), (1024, 640)])
def test_dense_hits_in_every_zoom_and_the_velocity_lane(plain):
    sid = plain.evaluate("() => S.sid")
    for name, step in (("Kick In", 0.05), (LONG_TRACK, 0.07)):
        invoke(plain, "events_set", sid=sid, name=name, events=[{"t": 0.2 + i * step, "v": 20 + (i * 7) % 100, "id": f"{name[0]}{i}"} for i in range(int(7.5 / step))])
    plain.evaluate("async () => { await loadProject(); }")
    plain.wait_for_function(IDLE)
    for n, (t0, t1) in enumerate([(0, 8), (0, 1), (2.0, 2.3), (2.0, 2.02), (0, 0.005)]):
        plain.evaluate("([a, b]) => setView(a, b)", [t0, t1])
        plain.wait_for_function(IDLE)
        plain.keyboard.press("Tab")
        settle(plain)
        check(plain, f"standalone-dense-zoom{n}", plain.wh)
    plain.evaluate("() => { setView(0, 8); if (!VL.on) vlToggle(); }")
    plain.wait_for_function(IDLE)
    plain.keyboard.press("Tab")
    settle(plain)
    check(plain, "standalone-velocity-lane", plain.wh)


# ======================================================================================= #707: the plugin page with dense hits, the lanes' hit lines, small heights

def dense_hits(page, step=0.05):
    """Dense hits on two tracks (about 150 and 100 hits): the numbers and the lines of the lanes meet at every zoom."""
    sid = page.evaluate("() => S.sid")
    for name, st in (("Kick In", step), (LONG_TRACK, step * 1.4)):
        invoke(page, "events_set", sid=sid, name=name, events=[{"t": 0.2 + i * st, "v": 20 + (i * 7) % 100, "id": f"{name[0]}{i}"} for i in range(int(7.5 / st))])
    page.evaluate("async () => { await loadProject(); }")
    page.wait_for_function(IDLE)


def note_and_pill(page):
    """The status notes of the plugin page (the note of the outside-host strip) and the review counter, both shown."""
    page.evaluate("p => { HT.take(p); }", rows_payload())
    page.wait_for_selector("#hostOutsideNote")
    page.evaluate("() => { RQ.timer = -1; const e = document.getElementById('stReview'); e.classList.remove('hidden', 'done'); e.textContent = '12 / 128'; }")


def fires(page, state, kind, css=None, root=None):
    """The planted case: a style makes the defect, the audit must report `kind`; the style is taken away again."""
    tag = page.add_style_tag(content=css)
    page.wait_for_timeout(100)
    res = audit(page, root=root)
    got = sorted({f["kind"] for f in res["findings"]})
    tag.evaluate("e => e.remove()")
    page.wait_for_timeout(50)
    assert kind in got, f"{state}: the planted defect was not found ({got})\n{describe(res)}"
    return res


def strike(page):
    """Draw a line through the last recorded text of a lane canvas, in the device pixels of the hook (a hit line over a number)."""
    n = page.evaluate("""() => { let n = 0; for (const [cv, r] of window.__DSCV) { if (!cv.isConnected || !r.texts.length || cv.getClientRects().length === 0) continue;
      const t = r.texts[r.texts.length - 1], ctx = cv.getContext('2d'); ctx.save(); ctx.setTransform(1, 0, 0, 1, 0, 0); ctx.globalAlpha = 1; ctx.strokeStyle = '#fff'; ctx.lineWidth = 2;
      ctx.beginPath(); ctx.moveTo(Math.round((t.l + t.r) / 2), 0); ctx.lineTo(Math.round((t.l + t.r) / 2), cv.height); ctx.stroke(); ctx.restore(); n++; } return n; }""")
    assert n >= 1, "no lane canvas holds a text to strike"


@hosted
def test_host_dense_hits_the_numbers_the_info_line_the_review_counter_and_the_status_notes(host):
    dense_hits(host)
    note_and_pill(host)
    for n, (t0, t1) in enumerate([(0, 8), (0, 1), (2.0, 2.3), (2.0, 2.02)]):
        host.evaluate("([a, b]) => setView(a, b)", [t0, t1])
        host.wait_for_function(IDLE)
        host.keyboard.press("Tab")
        host.wait_for_function("() => !!S.sel")
        settle(host)
        res = check(host, f"host-dense-zoom{n}", host.wh)
        assert host.locator("#stReview").is_visible() and host.locator("#hostOutsideNote").is_visible()
    assert host.evaluate("() => { const e = document.getElementById('infoLine'); return !!e && e.getClientRects().length > 0 && e.textContent.trim().length > 0; }"), "the info line of the selected hit is shown"
    assert res["canvas"]["texts"] >= 1, "the number of the selected hit was recorded"


def test_host_the_dense_hits_checks_can_fire(host_app, make_project, tmp_path):
    """The planted cases of the check above (640 x 360): a cut info line, a review counter moved onto its neighbour, a cut status note, a line through the hit number."""
    size(host_app, (640, 360))
    host_open(host_app, long_project(make_project, tmp_path))
    host_app.evaluate("() => { document.getElementById('hostIntro')?.remove(); setTrackHeight('large'); }")
    dense_hits(host_app)
    note_and_pill(host_app)
    host_app.evaluate("() => setView(0, 1)")
    host_app.wait_for_function(IDLE)
    host_app.keyboard.press("Tab")
    host_app.wait_for_function("() => !!S.sel")
    settle(host_app)
    arm(host_app)
    assert audit(host_app)["findings"] == [], "clean before the planting"
    clip = " { max-width: 24px !important; overflow: hidden !important; text-overflow: clip !important; white-space: nowrap !important; display: inline-block !important; }"
    fires(host_app, "info line", "cut", css="#infoLine, #infoLine *" + clip)
    fires(host_app, "review counter", "overlap", css="#stReview { position: relative; left: 60px; }")   # #943: onto the next control: the note before it is an icon at 640 px
    fires(host_app, "status note", "cut", css="#hostOutsideNote" + clip + " body #statusbar #hostOutsideNote { font-size: 11px !important; }")   # #943: an icon at 640 px, so the plant shows its text
    strike(host_app)
    res = audit(host_app)
    assert any(f["kind"] == "canvas-line" for f in res["findings"]), describe(res)
    arm(host_app)
    assert audit(host_app)["findings"] == [], "clean again after the repaint"


# ---------------------------------------------------------------------------------------- the hit lines of the GPU lanes

def lane_lines(page):
    """What the hook recorded on the lane canvases: the number of vertical lines (hit lines, guides) and of texts. The wave lanes are WebGL2, their hit lines
    and numbers are Canvas 2D on top of them, so the hook sees them: the line positions come from the page state, not from pixels."""
    return page.evaluate("""() => { let lines = 0, texts = 0, tall = 0;
      for (const [cv, r] of window.__DSCV) { if (!cv.isConnected || cv.getClientRects().length === 0) continue; texts += r.texts.length;
        for (const l of r.lines) { lines++; if (!l.rect && Math.abs(l.x1 - l.x0) < 0.5 && Math.abs(l.y1 - l.y0) > cv.height * 0.5) tall++; } }
      return { lines, texts, tall, gl: !!glEngine() }; }""")


def lane_state(page):
    """Dense hits, a Learn mark on the selected hit (a bar and ticks in the top rows of the lane), a selected hit next to close ones, the playhead."""
    dense_hits(page, 0.03)
    page.evaluate("() => { S.playhead = 0.5; setView(0, 1); }")
    page.wait_for_function(IDLE)
    page.keyboard.press("Tab")
    page.wait_for_function("() => !!S.sel")
    page.keyboard.press("k")   # Learn This: the mark bar and its ticks are drawn in the spike lane
    settle(page)


@standalone([(1280, 800), (1024, 640)])
def test_the_gpu_lanes_hit_lines_and_guides_do_not_cross_a_canvas_label(plain):
    lane_state(plain)
    for n, (t0, t1) in enumerate([(0, 1), (0.4, 0.8), (0.5, 0.56)]):
        plain.evaluate("([a, b]) => setView(a, b)", [t0, t1])
        plain.wait_for_function(IDLE)
        plain.keyboard.press("Tab")
        settle(plain)
        res = check(plain, f"standalone-lane-lines{n}", plain.wh)
        seen = lane_lines(plain)
        assert seen["gl"], "the page runs the WebGL2 lanes"
        assert seen["tall"] >= 10 and seen["texts"] >= 1, seen   # hit lines were recorded, and a label: the check could cross them


@hosted
def test_host_the_gpu_lanes_hit_lines_and_guides_do_not_cross_a_canvas_label(host):
    lane_state(host)
    for n, (t0, t1) in enumerate([(0, 1), (0.4, 0.8)]):
        host.evaluate("([a, b]) => setView(a, b)", [t0, t1])
        host.wait_for_function(IDLE)
        host.keyboard.press("Tab")
        settle(host)
        check(host, f"host-lane-lines{n}", host.wh)
        seen = lane_lines(host)
        assert seen["tall"] >= 10 and seen["texts"] >= 1, seen


@standalone([(1280, 800)])
def test_a_hit_line_or_a_guide_over_a_lane_label_fails_the_check(plain):
    """The planted cases: a vertical hit line through the number of the selected hit, and a horizontal guide through it. Both are found; a plate over the line is not."""
    lane_state(plain)
    arm(plain)
    assert audit(plain)["findings"] == [], "clean before the planting"
    strike(plain)
    res = audit(plain)
    assert any(f["kind"] == "canvas-line" for f in res["findings"]), describe(res)
    arm(plain)
    plain.evaluate("""() => { for (const [cv, r] of window.__DSCV) { if (!cv.isConnected || !r.texts.length || cv.getClientRects().length === 0) continue;
      const t = r.texts[r.texts.length - 1], ctx = cv.getContext('2d'); ctx.save(); ctx.setTransform(1, 0, 0, 1, 0, 0); ctx.globalAlpha = 1; ctx.strokeStyle = '#fff'; ctx.lineWidth = 1;
      ctx.beginPath(); ctx.moveTo(0, Math.round((t.t + t.b) / 2)); ctx.lineTo(cv.width, Math.round((t.t + t.b) / 2)); ctx.stroke(); ctx.restore(); } }""")
    res = audit(plain)
    assert any(f["kind"] == "canvas-line" for f in res["findings"]), describe(res)
    arm(plain)
    assert audit(plain)["findings"] == []


# ---------------------------------------------------------------------------------------- small heights: Inspector, Learn row, keys help, export

def learn_rows_open(page):
    """The Inspector open on the track with a Learn mark, every fold open and the list of marks open."""
    dense_hits(page)
    page.evaluate("() => { setView(0, 2); }")
    page.wait_for_function(IDLE)
    page.keyboard.press("Tab")
    page.wait_for_function("() => !!S.sel")
    page.keyboard.press("k")
    page.evaluate("""n => { setInspector(true, false); for (const k of INS_SEC_ORDER) INSSEC.open[k] = true; setSelTrack(n); syncInspector(true); insSecApply();
      document.querySelectorAll('#inspector details.lnList').forEach(d => { d.open = true; }); }""", "Kick In")
    settle(page)
    assert page.evaluate("() => document.querySelectorAll('#inspector .lnRows .lnMk').length") >= 1, "a Learn mark is listed"


def learn_in_view(page):
    """Scroll the Learn row (buttons, filter, list of marks) into the middle of the Inspector: at a small height it is below the fold."""
    page.evaluate("() => document.querySelector('#inspector .lnRows').scrollIntoView({ block: 'center' })")
    page.wait_for_timeout(100)
    assert page.evaluate("() => { const r = document.querySelector('#inspector .lnBtns').getBoundingClientRect(); return r.top >= 0 && r.bottom <= innerHeight; }"), "the Learn buttons are in the window"


@hosted
def test_host_the_inspector_with_the_learn_row_and_its_marks_at_a_small_height(host):
    learn_rows_open(host)
    check(host, "host-learn-row-top", host.wh)
    learn_in_view(host)
    check(host, "host-learn-row", host.wh)
    host.evaluate("() => { const i = document.getElementById('inspector'); i.scrollTop = i.scrollHeight; }")
    host.wait_for_timeout(100)
    check(host, "host-learn-row-bottom", host.wh)


@hosted
def test_host_the_keys_help_at_a_small_height(host):
    host.evaluate("() => DSHelp.open('shortcuts')")
    host.wait_for_function("() => !document.querySelector('#helpModal').classList.contains('hidden')")
    host.wait_for_function("() => document.querySelectorAll('#helpBox kbd, #helpBox tr').length > 5")
    check(host, "host-keys-help", host.wh, root="#helpModal")
    host.evaluate("() => document.querySelector('#helpModal').classList.add('hidden')")


@hosted
def test_host_the_export_dialog_and_the_export_menu_at_a_small_height(host):
    host.evaluate("() => { openExport(); }")
    host.wait_for_function("() => EX.open")
    host.wait_for_timeout(250)
    check(host, "host-export", host.wh, root="#exportModal")
    host.evaluate("() => { document.querySelector('#exCancel, #exportModal .exClose')?.click(); }")
    host.evaluate("() => hostMenuOpen()")
    host.wait_for_selector("#hostMenu:not(.hidden)")
    assert host.evaluate("() => /export/i.test(document.getElementById('hostMenu').textContent)"), "the export item is in the menu panel"
    check(host, "host-export-menu", host.wh, root="#hostMenu")
    host.evaluate("() => hostMenuClose(false)")


def test_host_the_small_height_checks_can_fire(host_app, make_project, tmp_path):
    """The planted cases (640 x 360): a cut Learn button, a cut key in the keys help, a cut export option; each is clean before the planting."""
    size(host_app, (640, 360))
    host_open(host_app, long_project(make_project, tmp_path))
    host_app.evaluate("() => { document.getElementById('hostIntro')?.remove(); setTrackHeight('large'); }")
    learn_rows_open(host_app)
    learn_in_view(host_app)
    cut = " { max-width: 18px !important; overflow: hidden !important; text-overflow: clip !important; white-space: nowrap !important; display: inline-block !important; }"
    assert audit(host_app)["findings"] == [], "the Inspector is clean before the planting"
    fires(host_app, "learn row", "cut", css="#inspector .lnBtns .btn, #inspector .lnTxt" + cut)
    fires(host_app, "learn row overlap", "overlap", css="#inspector .lnBtns .lnForget { position: relative; left: -50px; }")
    host_app.evaluate("() => DSHelp.open('shortcuts')")
    host_app.wait_for_function("() => document.querySelectorAll('#helpBox kbd, #helpBox tr').length > 5")
    assert audit(host_app, root="#helpModal")["findings"] == []
    fires(host_app, "keys help", "cut", css="#helpBox kbd, #helpBox td" + cut, root="#helpModal")
    host_app.evaluate("() => document.querySelector('#helpModal').classList.add('hidden')")
    host_app.evaluate("() => { openExport(); }")
    host_app.wait_for_function("() => EX.open")
    host_app.wait_for_timeout(250)
    assert audit(host_app, root="#exportModal")["findings"] == []
    fires(host_app, "export", "cut", css="#exportModal label, #exportModal button" + cut, root="#exportModal")


@standalone([(1280, 800)])
def test_the_marks_of_a_closed_details_in_the_learn_row_are_not_audited(plain):
    """#707: the closed list of Learn marks keeps boxes for its rows (they lay over the head of the next fold). The audit saw them as an overlap.
    The premise is checked first (the rows have boxes and lie over the next head), so the test would fail if the audit looked at them."""
    lane_state(plain)
    prem = plain.evaluate("""() => { const d = document.querySelector('#inspector details.lnList'), r = d.querySelector('.lnMk'), h = document.querySelector('#inspector .insSec:has(.lnList) + .insSec > .insSecHead');
      const a = r.getBoundingClientRect(), b = h.getBoundingClientRect(); return { open: d.open, boxes: r.getClientRects().length, over: a.bottom > b.top + 1 && a.top < b.bottom }; }""")
    assert prem == {"open": False, "boxes": 1, "over": True}, prem
    res = audit(plain, root="#inspector")
    assert [f for f in res["findings"] if "lnMk" in f["path"]] == [], describe(res)
    plain.evaluate("() => { document.querySelector('#inspector details.lnList').open = true; }")
    plain.wait_for_timeout(100)
    assert plain.evaluate("() => document.querySelector('#inspector details.lnList').open")   # open: the rows are shown and audited by the Inspector states above


def test_a_text_that_ends_in_its_own_ellipsis_box_inside_the_window_is_no_cut_but_a_clip_less_one_is(lab):
    """#707: the status message is clipped by its own box (ellipsis, full text in the title): its long text beyond the window is no cut. Without the clip it is."""
    long = "a long status message " * 12
    row = '<span style="position:fixed;left:300px;top:100px;width:150px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" %s>' + long + '</span>'
    plant(lab, row % ('title="' + long + '"'))
    lab.evaluate("() => { const e = document.querySelector('#__plant span'); e.style.left = (innerWidth - 150) + 'px'; }")
    assert audit(lab, root="#__plant")["findings"] == []
    plant(lab, '<span style="position:fixed;left:300px;top:100px;white-space:nowrap">' + long + '</span>')
    assert "cut" in {f["kind"] for f in audit(lab, root="#__plant")["findings"]}


# ======================================================================================= #717: canvas colours read the CSS tokens

WELL_CV = """() => { let c = document.getElementById('__wellcv'); if (!c) { c = document.createElement('canvas'); c.id = '__wellcv';
  c.width = 160; c.height = 30; document.body.appendChild(c); }
  const ctx = c.getContext('2d'); ctx.clearRect(0, 0, 160, 30); ctx.font = '12px sans-serif'; ctx.globalAlpha = 1;
  ctx.fillText('1/4', 10, 20); hitLabelPlate(ctx, '1/4', 10, 20); }"""

PLATE_COLS = """() => { const c = document.getElementById('__wellcv');
  return [...((window.__DSCV && window.__DSCV.get(c)) || { plates: [] }).plates].map(p => p.col || ''); }"""


def test_the_hit_label_plate_reads_the_well_token(lab):
    """#717: the plate behind the selected hit's number is the --well token, not a literal. The test changes --well
    on the page, draws again and reads the label background from the canvas state: false before the change."""
    layout_audit.hook(lab)
    lab.evaluate(WELL_CV)
    assert not lab.evaluate(PLATE_COLS) or all(c != "#7f00ff" for c in lab.evaluate(PLATE_COLS)), "the new colour is there before the change"
    lab.evaluate("n => document.documentElement.style.setProperty('--well', n)", "#7f00ff")
    lab.evaluate(WELL_CV)   # draw again: the token was re-read (the observer of wave.js cleared the cache)
    cols = lab.evaluate(PLATE_COLS)
    assert "#7f00ff" in cols, cols
    lab.evaluate("() => document.getElementById('__wellcv').remove()")


def test_canvas_colours_read_the_tokens():
    """#717: no canvas colour literal that equals a token value of style.css is left in static/*.js (a draw reads the
    tokens). A literal is fine as the fallback argument of a token read (CSS_TOKEN, wvTok, get, getPropertyValue) and
    in ROLE_COLORS (data mirrored from role_color in crates/app/src/roles.rs, not a theme colour). The report is the
    count of token-read fallbacks that now carry the canvas colours: FAIL on 0 (nothing was replaced)."""
    static = ROOT / "static"
    css = (static / "style.css").read_text()
    token_vals = {m.group(1).strip().lower() for m in re.finditer(r"--[a-z0-9-]+:\s*([^;]+);", css)}
    token_vals = {v for v in token_vals if re.fullmatch(r"#[0-9a-fA-F]{3,8}|rgba?\([^)]*\)", v)}
    assert token_vals, "style.css has no colour tokens: the check cannot fire"
    bad, reads = [], 0
    fallback_before = [r"(?:CSS_TOKEN|wvTok|get)\s*\([^()]*,\s*$",                       # an argument of an open token read
                       r"(?:CSS_TOKEN|wvTok|get|getPropertyValue)\s*\([^()]*\)[^,]*\|\|\s*$"]   # the value after the || of a token read
    for f in sorted(static.glob("*.js")):
        code = re.sub(r"/\*.*?\*/", "", f.read_text(), flags=re.S)
        for ln, line in enumerate(code.splitlines(), 1):
            line = re.sub(r"//.*", "", line)
            for m in re.finditer(r"""["'](#\w{3,8}|rgba?\([^)]*\))["']""", line):
                if m.group(1).lower() not in token_vals:
                    continue
                if "ROLE_COLORS" in line:   # the role palette is data (crates roles.rs), not a theme colour
                    continue
                if any(re.search(p, line[:m.start()]) for p in fallback_before):
                    reads += 1
                    continue
                bad.append(f"{f.name}:{ln}: {m.group(1)}")
    print(f"canvas colours: {reads} literals are token-read fallbacks (the replaced literals)")
    assert reads > 0, "no canvas colour is a token-read fallback: the ticket replaced 0 literals"
    assert bad == [], "colour literals equal to a token value, not a token read:\n" + "\n".join(bad)


# ---------------------------------------------------------------------------------------- #828: a doubtful hit is selected

REVIEW_SIZES = [(640, 600), (1000, 600), (1280, 600), (1600, 600)]
REVIEW_WHY = ["very soft hit, a ghost note", "quiet hit that sounds like a louder one"]


def doubtful_selected(page):
    """The second hit of Kick In is selected and rated doubtful (the longest reasons), so the counter, the check and the reason show."""
    page.evaluate("""why => { const n = 'Kick In', e = S.events[n][1]; S.selTrack = n; S.sel = { track: n, index: 1 }; RQ.timer = -1;
      RQ.at.set(e, { key: rqKey(e), r: { c: 0.25, doubt: true, why } });
      const c = document.getElementById('stReview'); c.classList.remove('hidden', 'done'); c.textContent = '3 / 128';
      updateStatus(); }""", REVIEW_WHY)
    page.wait_for_function("() => !document.getElementById('stReviewOk').classList.contains('hidden')")
    settle(page)


@pytest.mark.parametrize("plain", REVIEW_SIZES, ids=ids(REVIEW_SIZES), indirect=True)
def test_a_doubtful_hit_selected_standalone(plain):
    doubtful_selected(plain)
    assert plain.locator("#stReview").is_visible() and plain.locator("#stReviewOk").is_visible()
    if plain.wh[0] > 640:
        check(plain, "standalone-doubtful", plain.wh)
        return
    # 640 px is the minimum window width. Its old limits are not this ticket's: the top bar wraps and the info line cuts a field of the hit
    # (Sample, Velocity) with any selected hit. Every other finding, and any finding on the review controls or the Doubt field, fails.
    res = audit(plain)
    old = [f for f in res["findings"] if f["path"] == "header#topbar"]
    new = [f for f in res["findings"] if f not in old]
    assert new == [], f"640 px:\n{describe({**res, 'findings': new})}"
    assert not any("stReview" in f["path"] or "ilDoubt" in f["path"] for f in res["findings"])


NARROW = [(w, 600) for w in (640, 641, 680, 720, 760, 800, 860, 861, 900)]


@pytest.mark.parametrize("plain", NARROW, ids=ids(NARROW), indirect=True)
def test_no_field_of_the_info_line_is_cut_in_a_narrow_standalone_window(plain):
    """Not only at the minimum width: the Sample field leaves the line before Velocity loses its room."""
    doubtful_selected(plain)
    cut = plain.evaluate("""() => { const b = document.getElementById('infoLine').getBoundingClientRect();
      return [...document.querySelectorAll('#ilFields > .ilf')].filter(e => e.getClientRects().length && e.getBoundingClientRect().right > b.right + 0.5)
        .map(e => e.querySelector('i').textContent); }""")
    assert cut == [], cut


TIP_JS = "() => document.getElementById('infoLine').title"


@pytest.mark.parametrize("plain", [(800, 600)], ids=ids([(800, 600)]), indirect=True)
def test_the_tooltip_of_the_reason_goes_with_the_hit_standalone(plain):
    doubtful_selected(plain)
    plain.evaluate("() => { S.sel = { track: S.selTrack, index: 0 }; updateStatus(); }")
    assert "Doubt" not in plain.evaluate(TIP_JS), "a sure hit: no reason in the tooltip"
    plain.evaluate("() => { S.sel = null; updateStatus(); drawInfo(); }")
    assert plain.evaluate(TIP_JS) == "", "no hit: no tooltip"


@pytest.mark.parametrize("host", [(800, 600)], ids=ids([(800, 600)]), indirect=True)
def test_the_tooltip_is_empty_without_a_hit_host(host):
    doubtful_selected(host)
    host.evaluate("() => { S.sel = null; updateStatus(); drawInfo(); }")
    assert host.evaluate(TIP_JS) == "", "no hit: no tooltip of the last hit"


@pytest.mark.parametrize("host", REVIEW_SIZES, ids=ids(REVIEW_SIZES), indirect=True)
def test_host_a_doubtful_hit_selected(host):
    doubtful_selected(host)
    assert host.locator("#stReview").is_visible() and host.locator("#stReviewOk").is_visible()
    check(host, "host-doubtful", host.wh)
    shown = host.evaluate("() => document.getElementById('ilDoubtF').getClientRects().length > 0")
    tip = host.evaluate("() => document.getElementById('infoLine').title")
    assert all(w in tip for w in REVIEW_WHY), tip              # shown or not, the tooltip keeps the whole reason
    if host.wh[0] >= 1280:
        assert shown, "1280 px and more: the strip has room for the reason after Velocity"
