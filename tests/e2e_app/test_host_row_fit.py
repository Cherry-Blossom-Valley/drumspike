"""#974 (DAW plugin page): at the small Track Height the rows get lower when they do not fit, so that more tracks are whole (host mode only).

The numbers: the small row is a spike lane of 34 px, a wave lane of 56 px and 1 px of border; the floor is the strip lanes (STRIP_LANES: 16 and 34).
At 1600 x 440 more rows are whole at the floor than at the small height. The standalone page keeps every size.
Under HOST_COMPACT_H (420 px) the compact rows of #999 take over (test_host_compact_rows.py)."""
import pytest

from app_support import open_project
from layout_audit import audit, describe
from test_host_page import analyzed, host_open

NINE = tuple((f"Track {i}", role, 36 + i) for i, role in enumerate(("kick", "snare", "tom", "tom", "tom", "hat", "cymbal", "cymbal", "other")))

GEOM = """() => { const sc = document.getElementById('lanesScroll'), rows = [...sc.querySelectorAll('.track')].filter(r => r.offsetHeight > 0);
  const end = sc.getBoundingClientRect().top + sc.clientHeight - parseFloat(getComputedStyle(sc).paddingBottom), st = document.documentElement.style;
  return { whole: rows.filter(r => r.getBoundingClientRect().bottom <= end + 0.5).length, rows: rows.map(r => r.offsetHeight),
    wave: rows.map(r => r.querySelector('canvas.wave').clientHeight), spike: rows.map(r => r.querySelector('canvas.spike').offsetHeight),
    store: rows.map(r => r.querySelector('canvas.wave').height / devicePixelRatio), lowered: sc.classList.contains('hostLowRows'),
    vars: [st.getPropertyValue('--spike-h'), st.getPropertyValue('--wave-h')], body: [...document.body.classList].filter(c => c.startsWith('host')) }; }"""

LOWERED = "() => document.getElementById('lanesScroll').classList.contains('hostLowRows')"


def settled(page):
    page.wait_for_function("() => !FR.raf && FR.flags === 0")
    page.wait_for_timeout(300)
    page.wait_for_function("() => !FR.raf && FR.flags === 0")
    return page.evaluate(GEOM)


def nine(page, folder, height):
    page.set_viewport_size({"width": 1600, "height": height})
    analyzed(page, folder)
    page.evaluate("() => setTrackHeight('small', false)")
    return settled(page)


@pytest.fixture
def host(host_app):
    yield host_app
    host_app.set_viewport_size({"width": 1600, "height": 800})


def test_nine_rows_get_lower_so_that_six_are_whole(host, make_project):
    g = nine(host, make_project(tracks=NINE, seconds=6.0), 440)
    assert g["whole"] == 6, g   # fewer at the small height of 91 px
    assert all(34 <= w < 56 for w in g["wave"]) and all(16 <= s < 34 for s in g["spike"]), g
    assert g["store"][:6] == g["wave"][:6], "the canvases in view have the new size (a row out of view has none)"
    assert g["lowered"], g


def test_two_rows_fill_the_panel_as_before(host, make_project):
    g = nine(host, make_project(tracks=NINE[:2], seconds=6.0), 330)
    assert not g["lowered"] and g["whole"] == 2 and all(w > 56 for w in g["wave"]) and g["spike"] == [34, 34], g


def test_medium_keeps_its_heights_and_small_is_lowered_again(host, make_project):
    g = nine(host, make_project(tracks=NINE, seconds=6.0), 600)
    assert g["lowered"] and g["whole"] > 5 and g["wave"][0] < 56, g
    host.evaluate("() => setTrackHeight('medium', false)")
    host.wait_for_function("() => !document.getElementById('lanesScroll').classList.contains('hostLowRows')")
    med = host.evaluate("() => TRACK_HEIGHTS.medium")
    got = settled(host)
    assert set(got["wave"]) == {med["wave"]} and set(got["spike"]) == {med["spike"]}, got
    host.evaluate("() => setTrackHeight('small', false)")
    host.wait_for_function(LOWERED)
    assert settled(host)["wave"] == g["wave"]


def test_a_row_with_its_own_height_switches_the_rule_off(host, make_project):
    g = nine(host, make_project(tracks=NINE, seconds=6.0), 440)
    assert g["lowered"], g
    host.evaluate("n => setRowHeights({ [n]: 1.5 })", NINE[0][0])
    host.wait_for_function("() => !document.getElementById('lanesScroll').classList.contains('hostLowRows')")
    own = settled(host)
    assert own["wave"] == [84] + [56] * 8 and own["spike"] == [34] * 9, own
    host.evaluate("() => setRowHeights({})")
    host.wait_for_function(LOWERED)
    assert settled(host)["wave"] == g["wave"]


def test_the_standalone_rows_keep_the_small_height(app, make_project):
    g = nine(app, make_project(tracks=NINE, seconds=6.0), 330)
    assert g["vars"] == ["34px", "56px"] and not g["lowered"] and g["body"] == [], g
    assert set(g["wave"]) == {56} and set(g["spike"]) == {34}, g
    app.set_viewport_size({"width": 1600, "height": 800})


# the handles of the DAW and two state strips (one with Retry): what a row header holds in a DAW
DAW = """() => { const ids = S.order.map((n, i) => [`q${i}`, n]), st = { state: 'ready', n: 1, why: '' };
  HT.take({ gen: 1, song_end: 12, gone: [], rows: ids.map(([id, n]) => ({ id, name: n + ' with a long DAW name', srcs: [n], clips: [{ src: n, a: 0, b: 6, s: 0, k: 1 }] })) });
  DLV.init(); DLV.take({ gen: 1, rows: ids.map(([id, n]) => ({ id, name: n, srcs: [n], midi: st, spike: st, audio: st })), merged: st, used: { spike: false, audio: false }, hint: 'x' });
  B.hostStates = async () => null; HST.init();
  HST.take({ gen: 1, doc_id: 'd', doc: { state: 'analysing', text: 'a', n: 0, m: 2, hits: 0, attention: 0 }, rows: [
    { id: 'q1', name: 'Track 1', state: 'analysing', text: 'analysing', hits: 0, srcs: [S.order[1]] },
    { id: 'q2', name: 'Track 2', state: 'failed', text: 'failed', hits: 0, retry: true, srcs: [S.order[2]] }] }); }"""

# per row header: a handle strip or a state strip that leaves the header, or that lies on a text or on the other strip
CLASH = """() => { const out = [];
  for (const th of document.querySelectorAll('#lanesScroll .thead')) {
    const box = th.getBoundingClientRect(), els = [...th.querySelectorAll('.tname, .tnote, .hostState > :not(.hstRowText), .tdel > *')].filter(e => e.getBoundingClientRect().height > 0);
    for (const [i, a] of els.entries()) { const r = a.getBoundingClientRect();
      if (r.top < box.top - 0.5 || r.bottom > box.bottom + 0.5) out.push(['cut', a.className]);
      for (const b of els.slice(i + 1)) { const q = b.getBoundingClientRect();
        if (Math.min(r.right, q.right) - Math.max(r.left, q.left) > 1 && Math.min(r.bottom, q.bottom) - Math.max(r.top, q.top) > 1) out.push(['overlap', a.className, b.className]); } } }
  return out; }"""


def test_lowered_row_headers_with_handles_and_states_cut_and_cover_nothing(host, make_project):
    nine(host, make_project(tracks=NINE, seconds=6.0), 440)
    host.evaluate(DAW)
    g = settled(host)
    assert g["lowered"] and g["whole"] == 6, g
    assert host.evaluate("() => [document.querySelectorAll('.tdel').length, document.querySelectorAll('.hostState').length]") == [9, 2]
    res = audit(host, root="#lanesScroll")
    assert res["checked"] > 8 and not res["findings"], describe(res)
    assert host.evaluate(CLASH) == []


def test_the_lowered_heights_stay(host, make_project):
    g = nine(host, make_project(tracks=NINE, seconds=6.0), 440)
    assert g["lowered"], g
    seen = host.evaluate("""async () => { const out = [], sc = document.getElementById('lanesScroll'), st = document.documentElement.style;
      for (let i = 0; i < 10; i++) { await new Promise(r => requestAnimationFrame(r)); out.push([st.getPropertyValue('--spike-h'), st.getPropertyValue('--wave-h'), sc.className, sc.clientHeight, sc.clientWidth].join()); }
      return out; }""")
    assert len(set(seen)) == 1, seen
