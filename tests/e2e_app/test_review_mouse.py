"""#828: the review of doubtful hits works with the mouse alone, in the standalone app and in the plugin page (a DAW often
keeps D and Y for itself). The counter in the status bar is a button (click = D, Shift+click = Shift+D); a check button
right of it confirms the selected doubtful hit (= Y) and shows only for such a hit; a click keeps the key focus on the lanes;
in a DAW the strip shows the reason of the selected doubtful hit after Velocity, whole or not at all.
The project is the one of the review queue test: 200 hits on two tracks, 10 of them planted doubtful."""
import pytest

from app_support import edits_done, open_project
from test_host_page import host_open
from test_review_confirm import wait_counter
from test_review_queue import build, expected_queue, onsets
from test_subtracks import js


def sel_key(page):
    return js(page, "() => S.sel ? `${S.sel.track}|${S.events[S.sel.track][S.sel.index].t}` : null")


def wait_sel(page, track, t):
    page.wait_for_function("([n, t]) => S.sel && S.sel.track === n && Math.abs(S.events[n][S.sel.index].t - t) < 1e-6", arg=[track, t])


def ok_visible(page):
    return js(page, "() => { const b = document.querySelector('#stReviewOk'); return !b.classList.contains('hidden') && b.getClientRects().length > 0; }")


def start(mode, app, host_app, make_project, tmp_path):
    folder = build(make_project, tmp_path)
    if mode == "host":
        host_open(host_app, folder)
        page = host_app
    else:
        open_project(app, folder)
        page = app
    js(page, "() => { S.sel = null; setView(0, 2); updateStatus(); }")
    wait_counter(page, "0 / 10")
    return page


@pytest.fixture(params=["standalone", "host"])
def rv(request, make_project, tmp_path):   # not named "page": the host_app fixture of conftest needs the built-in one
    app = request.getfixturevalue("app") if request.param == "standalone" else None
    host_app = request.getfixturevalue("host_app") if request.param == "host" else None
    return start(request.param, app, host_app, make_project, tmp_path)


def test_a_click_on_the_counter_selects_the_hit_of_d_and_shift_click_goes_back(rv):
    page = rv
    q = expected_queue()
    page.click("#stReview")
    wait_sel(page, q[0][0], q[0][1])
    page.click("#stReview")
    wait_sel(page, q[1][0], q[1][1])
    page.click("#stReview", modifiers=["Shift"])
    wait_sel(page, q[0][0], q[0][1])
    assert "Next doubtful hit (D)" in page.get_attribute("#stReview", "title")
    assert "0 of 10" in page.get_attribute("#stReview", "title")


def test_d_works_right_after_a_click(rv):
    page = rv
    q = expected_queue()
    page.click("#stReview")
    wait_sel(page, q[0][0], q[0][1])
    page.keyboard.press("d")                                          # the click took no key focus from the page
    wait_sel(page, q[1][0], q[1][1])
    assert js(page, "() => document.activeElement === document.body || !document.activeElement.closest('#statusbar')")


def test_the_check_confirms_the_hit_the_counter_counts_it_and_one_undo_takes_it_back(rv):
    page = rv
    q = expected_queue()
    assert not ok_visible(page)                                       # no hit selected
    page.click("#stReview")
    wait_sel(page, q[0][0], q[0][1])
    page.wait_for_function("() => !document.querySelector('#stReviewOk').classList.contains('hidden')")
    assert "(Y)" in page.get_attribute("#stReviewOk", "title") and page.inner_text("#stReviewOk").strip() == ""   # icon only
    page.click("#stReviewOk")
    wait_counter(page, "1 / 10")
    wait_sel(page, q[1][0], q[1][1])                                  # Y goes to the next doubtful hit
    edits_done(page)
    js(page, "() => undo()")
    wait_counter(page, "0 / 10")
    page.keyboard.press("y")                                          # Y still works after a click on the check
    wait_counter(page, "1 / 10")


def test_the_check_is_hidden_on_a_sure_hit_and_after_the_last_one(rv):
    page = rv
    q = expected_queue()
    sure = onsets()[0]
    js(page, "(t) => { S.sel = {track: 'Kick In', index: S.events['Kick In'].findIndex(e => Math.abs(e.t - t) < 1e-6)}; updateStatus(); }", sure)
    page.wait_for_timeout(300)
    assert not ok_visible(page)                                       # a hit without doubt
    page.click("#stReview")
    wait_sel(page, q[0][0], q[0][1])
    for k in range(1, 11):
        page.wait_for_function("() => !document.querySelector('#stReviewOk').classList.contains('hidden')")
        page.click("#stReviewOk")
        if k < 10:
            wait_counter(page, f"{k} / 10")
    page.wait_for_function("() => document.querySelector('#stReview').classList.contains('hidden')")
    page.wait_for_function("() => document.querySelector('#stReviewOk').classList.contains('hidden')")


def test_in_a_daw_the_strip_shows_the_reason_or_nothing(host_app, make_project, tmp_path):
    page = start("host", None, host_app, make_project, tmp_path)
    q = expected_queue()
    page.click("#stReview")
    wait_sel(page, q[0][0], q[0][1])
    page.wait_for_function("() => document.querySelector('#ilDoubt').textContent.length > 0")
    why = js(page, "() => document.querySelector('#ilDoubt').textContent")
    shown = js(page, """() => { const f = document.querySelector('#ilDoubtF'), r = f.getBoundingClientRect(), b = document.querySelector('#infoLine').getBoundingClientRect();
      return {vis: f.getClientRects().length > 0, inside: r.right <= b.right + 0.5, left: r.left >= document.querySelector('#ilVel').getBoundingClientRect().right}; }""")
    if shown["vis"]:
        assert shown["inside"] and shown["left"], shown                 # whole, after Velocity
    assert why in js(page, "() => document.querySelector('#infoLine').title")   # the tooltip keeps it either way
    page.set_viewport_size({"width": 640, "height": 360})
    page.wait_for_timeout(300)
    shown = js(page, """() => { const f = document.querySelector('#ilDoubtF'), r = f.getBoundingClientRect(), b = document.querySelector('#infoLine').getBoundingClientRect();
      return {vis: f.getClientRects().length > 0, inside: r.right <= b.right + 0.5}; }""")
    assert not shown["vis"] or shown["inside"], shown                 # never a cut text
    assert why in js(page, "() => document.querySelector('#infoLine').title")
