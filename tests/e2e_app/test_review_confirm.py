"""#697: a doubtful hit looks different in the lanes (a dashed line in the warning colour, a hollow diamond in the spike
lane), Y confirms the selected doubtful hit and selects the next one, and a counter in the status bar shows "done / found".
The project is the one of the review queue test: 200 hits on two tracks, 10 of them planted doubtful."""
from app_support import open_project
from test_review_queue import build, onsets, KICK_RESCUE
from test_subtracks import js

WARN = (232, 197, 71)


def counter(page):
    return js(page, "() => { const e = document.querySelector('#stReview'); return e.classList.contains('hidden') ? null : e.textContent; }")


def wait_counter(page, text):
    page.wait_for_function("s => { const e = document.querySelector('#stReview'); return !e.classList.contains('hidden') && e.textContent === s; }", arg=text)


def column(page, track, t):
    """The pixels of the spike lane at the hit line: {warn: pixels in the warning colour, lit: pixels not transparent}."""
    return js(page, """([track, t]) => {
      setView(t - 0.05, t + 0.05);
      drawHits(track);
      const c = rowOf(track).querySelector('.spike'), [W] = laneSize(c), k = c.width / W;
      const x = Math.round(Math.round(tToX(t, W)) * k), d = c.getContext('2d').getImageData(x - 1, 0, 3, c.height).data;
      let warn = 0, lit = 0;
      for (let i = 0; i < d.length; i += 4) if (d[i + 3] > 200) { lit++; if (Math.abs(d[i] - %d) < 12 && Math.abs(d[i + 1] - %d) < 12 && Math.abs(d[i + 2] - %d) < 12) warn++; }
      return {warn, lit};
    }""" % WARN, [track, t])


def test_a_doubtful_hit_looks_different_and_y_works_through_the_queue(app, make_project, tmp_path):
    open_project(app, build(make_project, tmp_path))
    wait_counter(app, "0 / 10")                                         # rated without a key: the draw asked the service
    t_doubt, t_sure = onsets()[10], onsets()[0]
    assert 10 in KICK_RESCUE
    d, s = column(app, "Kick In", t_doubt), column(app, "Kick In", t_sure)
    assert d["warn"] > 3 and s["warn"] == 0, (d, s)                       # the doubtful hit has the colour, the sure hit has not
    js(app, "() => { S.sel = null; setView(0, 2); updateStatus(); }")
    for k in range(1, 12):                                              # the first Y selects the first doubtful hit, ten more confirm one each
        app.keyboard.press("y")
        if k >= 2:
            wait_counter(app, f"{k - 1} / 10")
    app.wait_for_function("() => document.querySelector('#stMsg').textContent === 'all doubtful hits reviewed'")
    assert js(app, "() => document.querySelector('#stReview').classList.contains('done')")
    assert js(app, "(t) => rqState('Kick In', S.events['Kick In'].find(e => Math.abs(e.t - t) < 1e-6))", t_doubt) == "ok"
    assert column(app, "Kick In", t_doubt)["warn"] == 0                  # a confirmed hit looks like a sure one
    app.keyboard.press("d")
    app.wait_for_function("() => document.querySelector('#stMsg').textContent === 'no doubtful hits'")
