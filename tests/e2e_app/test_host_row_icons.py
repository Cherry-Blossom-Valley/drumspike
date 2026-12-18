"""#751: the state of a track row in a DAW plugin is an icon, the sentence is its tooltip, and no text of the row is cut.

Five states of a strip in a row header (waiting, analysing, failed with Retry, offline with Retry, ready with no hits). At 900x180 and 1316x420 each
visible part of the strip (icon, Retry) lies inside its row, and no visible text is cut (scrollWidth <= clientWidth). A fault run
(window.__hstIconFault: the icon is not drawn) shows that the asserts fail when the icon is missing. The standalone page has none of the elements."""
import pytest

from app_support import open_project
from test_host_firstopen import payload, row
from test_host_page import FOUR, analyzed
from test_host_strip import settle, shoot

SIZES = [(900, 180), (1316, 420)]
STATES = [
    ("waiting", "Kick In: waiting for the audio", False),
    ("analysing", "Kick In: analysing", False),
    ("failed", "Kick In: the analysis did not finish", True),
    ("offline", "Kick In: the DAW is offline", True),
    ("done", "Kick In: no hit found", False),
]

BOXES = """() => { const s = document.querySelector('#lanesScroll .hostState'); const r = s.closest('.track').getBoundingClientRect();
  const inside = e => { const b = e.getBoundingClientRect(); return b.left >= r.left - 1 && b.right <= r.right + 1 && b.top >= r.top - 1 && b.bottom <= r.bottom + 1; };
  const vis = e => { const b = e.getBoundingClientRect(); return b.width > 2 && b.height > 2; };
  const parts = [s, ...s.querySelectorAll('.hstIcon, .hstRetry')].filter(vis);
  const text = [...s.querySelectorAll('*')].filter(vis).filter(e => [...e.childNodes].some(n => n.nodeType === 3 && n.textContent.trim()));
  const i = s.querySelector('.hstIcon');
  return { inside: parts.map(inside), cut: text.filter(e => e.scrollWidth > e.clientWidth + 1).map(e => e.textContent),
           visibleText: text.map(e => e.textContent), icon: i ? [i.dataset.state, i.querySelectorAll('svg').length] : null, title: s.title,
           sr: s.querySelector('.hstRowText').textContent }; }"""


@pytest.fixture
def strip(host_app, make_project):
    analyzed(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("() => { B.hostStates = async () => window.__answer || null; B.hostRetry = async ids => ({ ok: true, started: ids, refused: [] }); HST.init(); }")
    yield host_app
    host_app.evaluate("() => { window.__hstIconFault = false; }")
    host_app.set_viewport_size({"width": 1600, "height": 800})


def show(page, state, text, retry, w, h):
    page.set_viewport_size({"width": w, "height": h})
    r = row("q1", "Kick In", state, text, [FOUR[0][0]], retry=retry)
    r["tip"] = text + ". Long explanation in the tooltip."
    page.evaluate("p => HST.take(p)", payload([r], "analysing", "Analysing: 0 of 1 track.", gen=page.evaluate("() => (window.__gen = (window.__gen || 100) + 1)")))   # a rising number: an older answer is dropped
    settle(page)


@pytest.mark.parametrize("w,h", SIZES)
@pytest.mark.parametrize("state,text,retry", STATES)
def test_each_state_has_its_icon_and_its_tooltip_and_nothing_is_cut(strip, state, text, retry, w, h):
    show(strip, state, text, retry, w, h)
    got = strip.evaluate(BOXES)
    assert got["icon"] == [state, 1], got
    assert got["title"].startswith(text) and got["sr"] == text, got
    assert all(got["inside"]) and not got["cut"], got
    assert got["visibleText"] in ([], ["Retry"]), got   # the sentence is not drawn in the row: only Retry is a visible text
    assert (got["visibleText"] == ["Retry"]) == retry, got
    if (w, h) == (900, 180) and state in ("analysing", "failed"):
        shoot(strip, f"strip-900x180-row-{state}.png")


def test_the_icons_differ_in_form(strip):
    shapes = {}
    for state, text, retry in STATES:
        show(strip, state, text, retry, 900, 180)
        shapes[state] = strip.evaluate("() => document.querySelector('.hostState .hstIcon').innerHTML")
    assert len({shapes[s] for s in ("waiting", "analysing", "failed", "offline", "done")}) == 5, "each state has its own icon"


def test_fault_run_the_icon_is_missing(strip):
    strip.evaluate("() => { window.__hstIconFault = true; }")
    show(strip, "failed", STATES[2][1], True, 900, 180)
    got = strip.evaluate(BOXES)
    assert got["icon"] is None
    with pytest.raises(AssertionError):
        assert got["icon"] == ["failed", 1], got
    strip.evaluate("() => { window.__hstIconFault = false; }")
    show(strip, "failed", STATES[2][1], True, 900, 180)
    assert strip.evaluate(BOXES)["icon"] == ["failed", 1]


def test_the_standalone_page_has_no_row_icons(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    assert app.evaluate("() => document.querySelectorAll('.hstIcon, .hostState').length") == 0
