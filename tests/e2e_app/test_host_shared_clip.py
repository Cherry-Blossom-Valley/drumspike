"""#872: a cloned clip shares the hits, the hit edits and the Learn marks with its original; the track header shows ONE small icon.

The plugin counts the audio modifications of a source and sends `mods` in the row of the state path (from 2 on). The page draws an icon after the
name in the header (no text, no control), its tooltip says "shared with N clips"; the first hit edit on such a track says "applies to N clips" in
the status line. At 1000x320, 900x180 and the default size the icon lies inside its header, the name gives way, and no text is cut. With one
modification, with no `mods`, and on the standalone page nothing is drawn (fault run: the icon is not drawn, the asserts fail)."""
import pytest

from app_support import open_project
from test_host_firstopen import payload, row
from test_host_page import FOUR, analyzed
from test_host_strip import settle, shoot

SIZES = [(1000, 320), (900, 180), (1316, 420)]
KICK = FOUR[0][0]

BOXES = """() => { const r = document.querySelector('#lanesScroll .track[data-name="%s"]');
  const h = r.querySelector('.thead').getBoundingClientRect(), i = r.querySelector('.tname .hostShared');
  if (!i) return null;
  const b = i.getBoundingClientRect();
  const hit = [...r.querySelectorAll('.thead button, .thead .hostState, .thead .tctl, .thead .tdel')].filter(e => { const c = e.getBoundingClientRect();
    return c.width > 2 && c.height > 2 && c.left < b.right && c.right > b.left && c.top < b.bottom && c.bottom > b.top; }).map(e => e.className);
  const tn = r.querySelector('.tname');
  return { inside: b.left >= h.left && b.right <= h.right && b.top >= h.top && b.bottom <= h.bottom, w: b.width, text: i.textContent, title: i.title, label: i.getAttribute('aria-label'),
           overlapped: hit, cut: tn.scrollWidth > tn.clientWidth + 1 && getComputedStyle(r.querySelector('.tname .tnm')).textOverflow !== 'ellipsis' }; }""" % KICK


def give(page, mods, gen):
    r = row("q1", "Kick In", "done", "Kick In: 9 hits", [KICK], hits=9)
    if mods is not None:
        r["mods"] = mods
    page.evaluate("p => HST.take(p)", payload([r], "done", "The track is ready: 9 hits.", gen=gen))
    settle(page)


@pytest.fixture
def host(host_app, make_project):
    analyzed(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("() => { B.hostStates = async () => window.__answer || null; HST.init(); window.__hstSharedFault = false; HST.told.clear(); }")
    yield host_app
    host_app.evaluate("() => { window.__hstSharedFault = false; }")
    host_app.set_viewport_size({"width": 1600, "height": 800})


@pytest.mark.parametrize("w,h", SIZES)
def test_the_icon_shows_the_count_in_its_tooltip_and_nothing_overlaps_or_is_cut(host, w, h):
    host.set_viewport_size({"width": w, "height": h})
    give(host, 2, 100 + w)
    got = host.evaluate(BOXES)
    assert got, "no icon with two modifications"
    assert got["inside"] and got["text"] == "" and got["w"] > 4, got
    assert got["title"] == "shared with 2 clips" and got["label"] == got["title"], got
    assert not got["overlapped"] and not got["cut"], got
    if (w, h) == (1000, 320):
        shoot(host, "shared-clip-1000x320.png")


def test_the_count_follows_the_plugin_and_one_modification_has_no_icon(host):
    give(host, 3, 201)
    assert host.evaluate(BOXES)["title"] == "shared with 3 clips"
    for n, gen in ((1, 202), (None, 203)):
        give(host, n, gen)
        assert host.evaluate(BOXES) is None, f"mods {n}: the sign must go"
    give(host, 2, 204)
    assert host.evaluate(BOXES) is not None
    assert host.evaluate("() => document.querySelectorAll('.hostShared').length") == 1


def test_the_first_hit_edit_says_it_applies_to_the_clips_once(host):
    give(host, 2, 301)
    name = host.evaluate("() => S.order[0]")
    assert name == KICK
    host.evaluate("() => { S.sel = { track: S.order[0], index: 0 }; return deleteSelectedHit(); }")
    host.wait_for_function("() => /applies to 2 clips/.test(document.querySelector('#stMsg').textContent)")
    n = host.evaluate("() => S.events[S.order[0]].length")
    host.evaluate("() => { setMsg('x'); S.sel = { track: S.order[0], index: 0 }; return deleteSelectedHit(); }")
    host.wait_for_function("n => S.events[S.order[0]].length < n", arg=n)
    assert host.evaluate("() => document.querySelector('#stMsg').textContent") == "x", "said once per track: the second edit adds no note"


def test_no_note_without_a_clone(host):
    give(host, None, 401)
    assert host.evaluate("n => HST.sharedTell(n)", KICK) == ""
    n = host.evaluate("() => (setMsg('x'), S.events[S.order[0]].length)")
    host.evaluate("() => { S.sel = { track: S.order[0], index: 0 }; return deleteSelectedHit(); }")
    host.wait_for_function("n => S.events[S.order[0]].length < n", arg=n)
    assert host.evaluate("() => document.querySelector('#stMsg').textContent") == "x"


def test_fault_run_the_icon_is_missing(host):
    host.evaluate("() => { window.__hstSharedFault = true; }")
    give(host, 2, 501)
    got = host.evaluate(BOXES)
    assert got is None
    with pytest.raises(AssertionError):
        assert got, "no icon with two modifications"


def test_the_standalone_page_has_no_icon_and_no_note(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    r = row("q1", "Kick In", "done", "x", [KICK], hits=9)
    r["mods"] = 2
    app.evaluate("p => { HST.take(p); HST.paintShared(); }", payload([r], "done", "x", gen=9))
    assert app.evaluate("() => document.querySelectorAll('.hostShared').length") == 0
    assert app.evaluate("n => HST.sharedTell(n)", KICK) == ""
