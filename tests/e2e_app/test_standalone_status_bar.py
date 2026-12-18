"""#762 (audit 1 and 6): the standalone page keeps its info line in the status bar like the plugin page, shows nothing while no hit is
selected, and keeps no finished state as text: "analysis done" is a check icon (the sentence is its tooltip), the built-in detector is
not named, and the review counter is there only while doubtful hits are open."""
import pytest
from playwright.sync_api import expect

from app_support import open_project
from test_editor import build, exact_events

SIZES = [(1316, 680), (1000, 560)]


@pytest.mark.parametrize("size", SIZES, ids=lambda s: f"{s[0]}x{s[1]}")
def test_the_info_line_is_in_the_status_bar_empty_without_a_hit_and_whole_with_one(app, make_project, tmp_path, size):
    app.set_viewport_size({"width": size[0], "height": size[1]})
    open_project(app, build(make_project, tmp_path, events={"Kick In": exact_events()}))
    assert app.evaluate("() => document.getElementById('infoLine').parentNode.id") == "statusbar"
    assert app.locator("#ilEmpty").count() == 0
    assert app.locator("#infoLine").inner_text().strip() == "", "no hit selected: no text"
    assert "No hit selected" not in app.inner_text("#statusbar")
    h0 = app.evaluate("() => document.getElementById('statusbar').getBoundingClientRect().height")
    app.keyboard.press("Tab")
    expect(app.locator("#ilFields")).to_be_visible()
    g = app.evaluate("""() => { const b = document.getElementById('statusbar').getBoundingClientRect(), l = document.getElementById('infoLine'),
      v = document.getElementById('ilVel').getBoundingClientRect();
      return { h: b.height, whole: l.scrollWidth <= l.clientWidth, velIn: v.top >= b.top && v.bottom <= b.bottom && v.right <= b.right }; }""")
    assert g["h"] == h0, "the bar keeps its height, so the lanes never move"
    assert g["whole"] and g["velIn"], g


def test_a_finished_analysis_is_a_check_icon_with_the_sentence_as_tooltip_and_then_the_bar_clears(app, make_project):
    open_project(app, make_project())
    app.evaluate("() => showProgressDone('analysis done')")
    expect(app.locator("#progressDone")).to_be_visible()
    assert app.evaluate("() => document.getElementById('progressWrap').title") == "analysis done"
    assert app.evaluate("() => { const r = document.getElementById('progressText').getBoundingClientRect(); return r.width <= 1 && r.height <= 1; }"), "the sentence is no visible text"
    assert app.locator("#progressTrack").is_hidden()
    assert app.locator("#progressText").text_content() == "analysis done", "a screen reader still reads it"
    app.evaluate("() => hideProgress()")
    expect(app.locator("#progressWrap")).to_be_hidden()
    app.evaluate("() => showProgress(40, 'Analyzing 1/2')")   # a running job is the bar and its words, no icon
    assert app.locator("#progressDone").is_hidden() and app.locator("#progressTrack").is_visible()
    assert app.evaluate("() => document.getElementById('progressWrap').title") == ""


def test_a_failed_analysis_keeps_its_words(app, make_project):
    open_project(app, make_project())
    app.evaluate("() => showProgress(100, 'analysis done: 1 of 2 failed')")
    assert app.locator("#progressDone").is_hidden()
    expect(app.locator("#progressText")).to_be_visible()


def test_the_detector_shows_only_when_it_is_not_the_built_in_one(app, make_project):
    open_project(app, make_project())
    app.evaluate("() => showDetector({ a: { state: 'done', detector: 'rust-dsp' } }, null)")
    assert app.locator("#stDet").text_content() == "" and app.locator("#stDet").is_hidden()
    assert app.evaluate("() => document.getElementById('stDet').title").startswith("detector: Built-in")
    app.evaluate("() => showDetector({ a: { state: 'done', detector: 'other-plugin' } }, null)")
    expect(app.locator("#stDet")).to_have_text("other-plugin")
    app.evaluate("() => showDetector({ a: { state: 'done', detector: 'rust-dsp' } }, null)")   # back to the built-in one: the text goes again
    assert app.locator("#stDet").is_hidden()


def test_the_review_counter_is_there_only_while_doubtful_hits_are_open(app, make_project):
    open_project(app, make_project())
    app.evaluate("() => { rqCount = () => ({ done: 2, total: 5 }); S.sid = S.sid || 'x'; rqCountSoon(); }")
    expect(app.locator("#stReview")).to_have_text("2 / 5")
    app.evaluate("() => { rqCount = () => ({ done: 5, total: 5 }); rqCountSoon(); }")
    expect(app.locator("#stReview")).to_be_hidden()
