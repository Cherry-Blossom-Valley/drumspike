"""#821: the info line says in plain words why a hit is doubtful, the same text in the standalone app and in a DAW.

The Doubt field shows the reasons (at most two, no detector term); the confidence is the tooltip of the field,
"confidence 0.42". In a DAW the strip shows Hit, Time and Velocity and the rest is the tooltip of the info line, so the
reason and the confidence are one line of it. The audio is generated (the project of the review queue test and the
four generated tracks of the host tests). Screenshots: $DRUMSPIKE_SHOT_DIR (default test-shots/)."""
import pytest

from app_support import shot_dir
from test_host_page import FOUR, analyzed
from test_review_queue import build, expected_queue, press_and_wait
from test_subtracks import js
from app_support import open_project

# the longest text the table can give: two reasons of 40 characters
LONGEST = ["tom hit, not on the inner kick mic", "quiet hit that sounds like a louder one"]
OLD_TERMS = ("gate", "flux", "median", "model", "rescue", "threshold", "foot", "edge", "onset")


def plant(page, why, c=0.25):
    """Rate the selected hit as doubtful with this answer of the service, then draw the info line."""
    page.evaluate("""([why, c]) => { const e = S.events[S.sel.track][S.sel.index];
      RQ.at.set(e, { key: rqKey(e), r: { c, doubt: true, why } }); updateStatus(); }""", [why, c])


def test_the_doubt_field_says_why_in_plain_words_and_the_tooltip_has_the_number(app, make_project, tmp_path):
    open_project(app, build(make_project, tmp_path))
    app.set_viewport_size({"width": 1280, "height": 700})
    press_and_wait(app, "d", "doubtful hit 1 of 10")
    want_track, _, want_c = expected_queue()[0]
    text = app.locator("#ilDoubt").inner_text()
    assert ("quiet kick" if want_track == "Kick In" else "fast roll") in text, text
    assert not text[:1].isdigit() and ":" not in text, text      # the line starts with the reason, not the number
    assert not any(t in text.lower() for t in OLD_TERMS), text
    tip = app.locator("#ilDoubt").get_attribute("title")
    assert tip.startswith(f"confidence {want_c:.2f}"), (tip, want_c)
    # the longest text fits at 1280 px and at 1024 px (the sizes of the layout audit): nothing cut, the status bar does not scroll
    for w in (1280, 1024):
        app.set_viewport_size({"width": w, "height": 700})
        plant(app, LONGEST)
        app.wait_for_timeout(200)
        box = app.evaluate("""() => { const f = document.getElementById('ilDoubtF').getBoundingClientRect(), s = document.getElementById('statusbar'),
          sr = s.getBoundingClientRect(), t = document.getElementById('ilDoubt'); return { left: f.left, right: f.right, sleft: sr.left, sright: sr.right,
          cut: t.scrollWidth > t.clientWidth + 1, sbCut: s.scrollWidth > s.clientWidth + 1 }; }""")
        assert not box["cut"] and not box["sbCut"], (w, box)
        assert box["left"] >= box["sleft"] - 1 and box["right"] <= box["sright"] + 1, (w, box)
        if w == 1280:
            plant(app, ["18 dB softer than usual", "very soft hit, a ghost note"])
            app.wait_for_timeout(200)
            clip = app.evaluate("() => { const r = document.getElementById('statusbar').getBoundingClientRect(); return { x: 0, y: r.top, width: innerWidth, height: r.height }; }")
            out = shot_dir("info-line-standalone-1280.png")
            out.parent.mkdir(parents=True, exist_ok=True)
            app.screenshot(path=str(out), clip=clip)


@pytest.fixture
def strip(host_app, make_project):
    host_app.set_viewport_size({"width": 900, "height": 180})
    analyzed(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.wait_for_function("() => !FR.raf && FR.flags === 0")
    yield host_app
    host_app.set_viewport_size({"width": 1600, "height": 800})


def test_in_a_daw_the_tooltip_of_the_info_line_has_the_plain_reason_and_the_confidence(strip):
    strip.evaluate("() => { const n = S.order[0]; S.selTrack = n; S.sel = { track: n, index: 1 }; updateStatus(); }")
    plant(strip, ["18 dB softer than usual", "very soft hit, a ghost note"], 0.25)
    strip.wait_for_timeout(200)
    tip = strip.evaluate("() => document.getElementById('infoLine').title")
    assert "Doubt: 18 dB softer than usual; very soft hit, a ghost note (confidence 0.25)" in tip, tip
    shown = strip.evaluate("() => [...document.querySelectorAll('#ilFields > .ilf')].filter(e => e.getBoundingClientRect().width > 0).map(e => e.querySelector('i').textContent)")
    assert shown == ["Hit", "Time", "Velocity", "Doubt"], shown       # #828: the reason stands after Velocity when the whole text fits (test_review_mouse.py: else it is the tooltip only)
    out = shot_dir("info-line-host-900x180.png")
    out.parent.mkdir(parents=True, exist_ok=True)
    strip.screenshot(path=str(out))
