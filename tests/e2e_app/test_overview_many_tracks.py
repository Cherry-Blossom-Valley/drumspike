"""#830: with many tracks the overview stays readable.

Nine drum tracks give rows of about 5 px; the waveform drawing keeps 4 px of a row as a margin, so nothing was left. A row under 12 px is a strip now:
the track colour over the full row, the loudness of the pixel column sets the strength. These tests read the pixels of the cached overview canvas
(OV.canvas) in standalone and in host mode (DAW song time): in every row a loud part, a quiet part and a rest differ clearly, rows of 12 px and more
keep their waveform, and scrolling the lanes does not draw the overview again. Each track: loud hits at 0.5 to 1.4 s, quiet hits at 2.5 to 3.4 s, rest after 4 s."""
import pytest

from app_support import open_project
from helpers import SR, synth_track, write_wav
from test_host_page import host_open

NAMES = ["Kick In", "Kick Out", "Snare Top", "Snare Bot", "Tom 1", "Tom 2", "Tom 3", "Overhead L", "Overhead R"]
LOUD, QUIET, REST = 1.0, 3.0, 5.0   # seconds into the track (the middle of each part)
HITS = [0.5, 0.7, 0.9, 1.1, 1.3, 2.5, 2.7, 2.9, 3.1, 3.3]
GAINS = [-3.0] * 5 + [-27.0] * 5


@pytest.fixture
def nine(make_project, tmp_path):
    """A project of nine tracks of 6 s with the loud, the quiet and the rest part above."""
    src = tmp_path / "nine"
    src.mkdir()
    specs = []
    for i, n in enumerate(NAMES):
        x, _ = synth_track(HITS, 6.0, gains_db=GAINS)
        specs.append((n, write_wav(src / f"{n}.wav", x), "kick" if i < 2 else "snare" if i < 4 else "tom", 36 + i))
    return make_project.builder.build_project(tmp_path / "pj", "Nine", specs, "copied")


ROWS = """() => { const c = OV.canvas, g = c.getContext('2d'), W = GEO.ovW, H = GEO.ovH, rows = S.order.length, rowH = H / rows, k = c.width / W, maxD = maxDur();
  return [...Array(rows).keys()].map(i => [LOUD, QUIET, REST].map(t => {
    const x = Math.floor(t / maxD * W * k), y0 = Math.round(i * rowH * k), y1 = Math.round((i + 1) * rowH * k) - Math.ceil(k) - 1;
    const d = g.getImageData(x, y0, 1, y1 - y0 + 1).data; let best = 0;   // the brightest pixel of the row's column, over the whole row
    for (let j = 0; j < d.length; j += 4) best = Math.max(best, d[j] + d[j + 1] + d[j + 2]);
    return best; })); }""".replace("LOUD", str(LOUD)).replace("QUIET", str(QUIET)).replace("REST", str(REST))


def shown(page):
    page.set_viewport_size({"width": 1600, "height": 800})
    page.evaluate("() => { setOverview(true, false); setView(0, maxDur()); }")
    page.wait_for_function("() => !FR.raf && FR.flags === 0")
    page.evaluate("() => drawOverview()")


def check_rows(page):
    rows = page.evaluate(ROWS)
    assert len(rows) == 9
    for i, (loud, quiet, rest) in enumerate(rows):
        assert loud - quiet >= 50 and quiet - rest >= 50, (i, rows[i])   # three clear steps in every row (sum of the three channels, max 765)
    assert page.evaluate("() => GEO.ovH / S.order.length") < 12


def host_rows(page):
    a = page.evaluate("() => S.order.slice()")
    return {"gen": 1, "song_end": 6.0, "gone": [], "rows": [
        {"id": f"q{i}", "name": n, "srcs": [n], "clips": [{"src": n, "a": 0.0, "b": 6.0, "s": 0.0, "k": 1.0}]} for i, n in enumerate(a)]}


def test_nine_tracks_show_loud_quiet_and_rest_in_every_row(app, nine):
    open_project(app, nine)
    shown(app)
    check_rows(app)


def test_nine_tracks_show_loud_quiet_and_rest_in_every_row_in_host_mode(host_app, nine):
    host_open(host_app, nine)
    host_app.evaluate("p => HT.take(p)", host_rows(host_app))
    shown(host_app)
    assert host_app.evaluate("() => HT.on()") is True
    check_rows(host_app)


def test_two_tracks_keep_their_waveform(app, make_project):
    """Rows of 26 px are no strip: the 2 px margin above and below the waveform stays free in a loud column."""
    open_project(app, make_project())
    shown(app)
    got = app.evaluate("""() => { const c = OV.canvas, g = c.getContext('2d'), k = c.width / GEO.ovW, rowH = GEO.ovH / 2, x = Math.floor(0.5 / maxDur() * GEO.ovW * k);
      const d = g.getImageData(x, 0, 1, Math.round(rowH * k)).data, lum = j => d[j * 4] + d[j * 4 + 1] + d[j * 4 + 2];
      return [lum(1), lum(Math.round(rowH * k) - 3), Math.max(...[...Array(d.length / 4).keys()].map(lum))]; }""")
    assert got[0] < 150 and got[1] < 150, got   # the margins are background
    assert got[2] > 300, got                      # the waveform is there


def test_scrolling_the_lanes_does_not_draw_the_overview_again(app, nine):
    open_project(app, nine)
    shown(app)
    app.evaluate("() => { window.__ovDraws = 0; const f = drawOverviewTracks; drawOverviewTracks = (...a) => { window.__ovDraws++; return f(...a); }; window.__ovCanvas = OV.canvas; }")
    for i in range(30):
        app.evaluate("i => { document.querySelector('#lanesScroll').scrollTop = i * 7; setView(0.05 * (i % 5), maxDur() - 0.05 * (i % 3)); }", i)
        app.wait_for_function("() => !FR.raf && FR.flags === 0")
    assert app.evaluate("() => [window.__ovDraws, OV.canvas === window.__ovCanvas]") == [0, True]


@pytest.fixture
def long_rest(make_project, tmp_path):
    """Nine tracks of 30 s: a tone to 10 s, a rest of 0.5 s, the tone again from 10.5 s. A 65536 bin is 1.4 s: the rest lies inside one."""
    np = pytest.importorskip("numpy")
    src = tmp_path / "long"
    src.mkdir()
    t = np.arange(30 * SR) / SR
    x = 0.5 * np.sin(2 * np.pi * 110 * t) * ((t < 10.0) | (t >= 10.5))
    specs = [(n, write_wav(src / f"{n}.wav", x), "tom", 40 + i) for i, n in enumerate(NAMES)]
    return make_project.builder.build_project(tmp_path / "pj", "Long", specs, "copied")


COLUMN = """t => { const c = OV.canvas, g = c.getContext('2d'), k = c.width / GEO.ovW, rowH = GEO.ovH / S.order.length;
  const d = g.getImageData(Math.floor(t / maxDur() * GEO.ovW * k), Math.round(rowH * k), 1, Math.round(rowH * k) - 2).data; let best = 0;
  for (let j = 0; j < d.length; j += 4) best = Math.max(best, d[j] + d[j + 1] + d[j + 2]);
  return best; }"""


def check_rest(page):
    assert page.evaluate("() => GEO.ovH / S.order.length") < 12
    before, rest, after = (page.evaluate(COLUMN, t) for t in (9.0, 10.25, 11.5))
    assert before - rest >= 100 and after - rest >= 100, (before, rest, after)   # the rest of 0.5 s is a dark column between two loud parts


def test_a_short_rest_inside_a_coarse_bin_shows_as_a_dark_column(app, long_rest):
    open_project(app, long_rest)
    shown(app)
    check_rest(app)


def test_a_short_rest_inside_a_coarse_bin_shows_as_a_dark_column_in_host_mode(host_app, long_rest):
    host_open(host_app, long_rest)
    host_app.evaluate("p => HT.take(p)", host_rows(host_app) | {"song_end": 30.0} | {"rows": [
        {"id": f"q{i}", "name": n, "srcs": [n], "clips": [{"src": n, "a": 0.0, "b": 30.0, "s": 0.0, "k": 1.0}]} for i, n in enumerate(NAMES)]})
    shown(host_app)
    assert host_app.evaluate("() => HT.on()") is True
    check_rest(host_app)
