"""#758 (audit 3, 4, 5): the Inspector keeps one place per fact.

3: level and pan live in the track header only (no #insMixBox); the numbers under the header sliders show while the slider is dragged or
   pointed at, not all the time.
4: no role line (#insRole); one note input (the number, the name is its tooltip); "from the name" is an icon next to the Role select.
5: the sentence under the loudness histogram is the tooltip of the histogram; the counts stay in .hgSensCount and #insHitsRow.
The pictures (DS_SHOT_TAG before / after) go to test-shots/. The host mode shows the same Inspector: the tests of 4 and 5 run there too."""
import os

import pytest

from app_support import shot_dir
from layout_audit import arm, audit, describe
from test_layout_no_cut import LONG_TRACK, host, hosted, plain, settle, size, standalone  # noqa: F401  (fixtures)

PIC = [(1316, 680), (1000, 560)]
TAG = os.environ.get("DS_SHOT_TAG", "after")
SHOW = """n => { localStorage.removeItem('dsg_ins_sec'); INSSEC.open = { ...INS_SEC_DEFAULT }; setInspector(true, false); setSelTrack(n); syncInspector(true); insSecApply(); }"""
OPEN = """() => { for (const k of INS_SEC_ORDER) INSSEC.open[k] = true; insSecApply(); }"""
MVAL = lambda page, ctl: page.evaluate(f"() => getComputedStyle(document.querySelector(\".track[data-name='Kick In'] .mval[data-for={ctl}]\")).visibility")  # noqa: E731


def pic(page, mode, state):
    page.screenshot(path=str(shot_dir(f"758-{TAG}-{mode}-{state}-{page.wh[0]}x{page.wh[1]}.png")))


def clean(page, root="#inspector"):
    """The layout audit of the Inspector: no cut text, no overlap."""
    arm(page)
    res = audit(page, root=root)
    assert res["checked"] >= 8, res["checked"]
    assert res["findings"] == [], describe(res)


# ---- finding 3

def test_level_and_pan_are_in_the_track_header_only(plain):
    plain.evaluate(SHOW, "Kick In")
    settle(plain)
    assert plain.evaluate("() => document.getElementById('insMixBox')") is None
    assert plain.evaluate("() => document.querySelectorAll('#inspector .mslider, #inspector .mval').length") == 0
    assert plain.evaluate("() => document.querySelectorAll('.track .tctl .mslider').length") == 2 * len(plain.evaluate("() => S.order"))


def test_the_header_numbers_show_only_while_the_slider_is_dragged_or_pointed_at(plain):
    sel = ".track[data-name='Kick In'] .mslider.vol"
    assert MVAL(plain, "vol") == "hidden" and MVAL(plain, "pan") == "hidden"
    assert plain.evaluate("() => document.querySelector(\".track[data-name='Kick In'] .mval[data-for=vol]\").textContent") == "0.0"   # the value is there, only not shown
    box = plain.locator(sel).bounding_box()
    x, y = box["x"] + box["width"] / 2, box["y"] + box["height"] / 2
    plain.mouse.move(x, y)                                   # pointed at
    assert MVAL(plain, "vol") == "visible" and MVAL(plain, "pan") == "hidden"
    plain.mouse.move(5, 5)
    assert MVAL(plain, "vol") == "hidden"
    plain.mouse.move(x, y)
    plain.mouse.down()                                       # dragged: the number follows, also when the pointer leaves the slider
    plain.mouse.move(x - 20, y, steps=3)
    plain.mouse.move(x - 20, y + 120, steps=3)
    assert MVAL(plain, "vol") == "visible"
    shown = plain.evaluate("() => document.querySelector(\".track[data-name='Kick In'] .mval[data-for=vol]\").textContent")
    assert shown == plain.evaluate("() => fmtDb(S.tracks['Kick In'].volume_db)") and shown != "0.0"
    plain.mouse.up()
    assert MVAL(plain, "vol") == "hidden"


# ---- findings 4 and 5, standalone and host

def one_note_and_role(page, name):
    assert page.evaluate("() => document.getElementById('insRole')") is None
    assert page.evaluate("() => document.querySelectorAll('#inspector input.pNote').length") == 0
    note = page.locator("#inspector .pNoteNum")
    assert note.count() == 1
    n = page.evaluate("n => S.tracks[n].note", name)
    assert note.input_value() == str(n) and note.get_attribute("title") == page.evaluate("n => nameFromNote(n)", n)
    note.fill("40")
    note.blur()
    assert note.get_attribute("title") == "E1" and page.evaluate("n => S.tracks[n].note", name) == 40
    # "from the name": an icon in the Role row, the words as label and tooltip
    page.evaluate("() => { const t = S.tracks[INS.name]; t.role_source = 'scheme'; t.role_match = 'kik'; insRoleControls(); }")
    icon = page.locator("#insRoleRow #insRoleSrc")
    assert icon.inner_text() == "Aa" and icon.get_attribute("aria-label") == "from the name" and "kik" in icon.get_attribute("title")
    assert page.evaluate("() => document.getElementById('insRoleSrcRow')") is None
    assert "from the name" not in page.evaluate("() => document.getElementById('inspector').innerText")
    page.evaluate("() => { const t = S.tracks[INS.name]; t.role_source = 'user'; insRoleControls(); }")
    assert page.locator("#insRoleSrc").inner_text() == "set by you"   # the other states keep their short words


def one_count(page):
    assert len(page.evaluate("() => document.querySelector('.hgLoudWrap').title")) <= 150   # the rule of test_calm_main_screen: a tooltip is short
    assert page.evaluate("() => document.querySelectorAll('.hgLoudInfo').length") == 0
    tip = page.evaluate("() => document.querySelector('.hgLoudWrap').title")
    assert "Peak level of each hit" in tip and " hits" in tip and "vel 20 at" in tip and "axis" in tip, tip
    assert page.locator(".hgSensCount").count() == 1 and page.locator("#insHitsRow").count() == 1
    assert page.evaluate("() => document.getElementById('insDetected').textContent") != ""


def test_the_standalone_inspector_has_one_note_one_role_hint_and_the_loudness_sentence_in_its_tooltip(plain):
    plain.evaluate(SHOW, "Kick In")
    plain.evaluate(OPEN)
    settle(plain)
    one_note_and_role(plain, "Kick In")
    plain.evaluate("() => insSecApply(); hgDraw()")
    settle(plain)
    one_count(plain)
    clean(plain)


@pytest.mark.parametrize("host", [(1316, 680)], ids=["1316x680"], indirect=True)
def test_host_the_inspector_has_one_note_one_role_hint_and_the_loudness_sentence_in_its_tooltip(host):
    host.evaluate(SHOW, LONG_TRACK)
    host.evaluate(OPEN)
    settle(host)
    assert host.evaluate("() => document.getElementById('insMixBox')") is None
    one_note_and_role(host, LONG_TRACK)
    host.evaluate("() => hgDraw()")
    settle(host)
    one_count(host)
    clean(host)


# ---- the pictures and the layout audit at the two sizes of the ticket

@pytest.mark.parametrize("plain", PIC, ids=lambda wh: f"{wh[0]}x{wh[1]}", indirect=True)
def test_pictures_and_layout_standalone(plain):
    plain.evaluate(SHOW, "Kick In")
    settle(plain)
    pic(plain, "app", "inspector")
    clean(plain)
    plain.evaluate(OPEN)
    settle(plain)
    pic(plain, "app", "open")
    clean(plain)


@pytest.mark.parametrize("host", PIC, ids=lambda wh: f"{wh[0]}x{wh[1]}", indirect=True)
def test_pictures_and_layout_host(host):
    host.evaluate(SHOW, LONG_TRACK)
    settle(host)
    pic(host, "host", "inspector")
    clean(host)
