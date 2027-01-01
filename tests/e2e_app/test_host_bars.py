"""#644 (DAW plugin page): in a DAW the counter and the ruler show the bars and beats of the DAW song.

The page time of a DAW row is song time (static/hosttime.js: a hit lies at clip.s + (t - clip.a) * clip.k), so the bars come from the tempo map of the
host, drawn by the Bars|Beats ruler and the counter that the page has. The plugin gives the map with plugin_host_tempo (the page reads it through
B.hostTransport.tempoMap, which the plugin shell sets). Here the test sets that hook. The seconds stay: the sub counter and the seconds ruler below the bar ruler.
The standalone app keeps its counter and its saved choice.

The map of the tests: bar 1 at song 1.0 s, 120 BPM (a beat is 0.5 s, a bar 2 s), from song 4.0 s 60 BPM (a beat is 1 s), 4/4."""
import pytest

from app_support import open_project
from test_host_page import FOUR, host_open

MAP = {"bpm": 120, "steps": [{"t": 4.0, "bpm": 60}], "meter": [4, 4], "changes": [], "bar1_s": 1.0}
NAMES = [n for n, *_ in FOUR]
TRACKS = tuple((n, r, k, [{"t": 0.5, "v": 100}]) for n, r, k in FOUR)


def idle(page):
    page.wait_for_function("() => !FR.raf && FR.flags === 0")


def give_map(page, tempo_map):
    page.evaluate("""async m => { B.hostTransport = B.hostTransport || {}; B.hostTransport.tempoMap = async () => m; await tmHostRefresh(); }""", tempo_map)
    idle(page)


def counters(page, pos):
    page.evaluate("() => { window.__ep = window.__ep || 0; }")
    page.evaluate("""p => { if (hostMode()) appOnPlayhead({ sid: S.sid, epoch: ++window.__ep, t_ns: performance.now() * 1e6, pos: p, playing: false }); else { S.playhead = p; invalidate(F.HEAD); } }""", pos)
    page.wait_for_function("p => Math.abs(PH.v - p) < 1e-9", arg=pos)
    idle(page)
    return page.evaluate("() => [document.getElementById('timeDisplay').textContent, document.getElementById('sampleDisplay').textContent]")


@pytest.fixture
def host(host_app, make_project):
    host_open(host_app, make_project(tracks=TRACKS, seconds=6.0))
    yield host_app
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.rebuild(); delete SETTINGS().ui.counterChosen; SETTINGS().ui.counter = 'seconds'; saveSettings(); }")


def test_the_counter_shows_bars_and_beats_of_the_daw_song_and_seconds_below(host):
    assert host.evaluate("() => TM.map") is None
    before = counters(host, 2.25)
    assert before[0] == "2.250000 s", "no map from the host: the seconds as today"
    give_map(host, MAP)
    assert host.evaluate("() => counterMode()") == "barsbeats"
    # song 1.0 s is bar 1 beat 1; 2.25 s is 2.5 beats later (120 BPM): beat 3 and half a beat
    assert counters(host, 1.0) == ["1|  1|    0", "1.000000 s"]
    assert counters(host, 2.25) == ["1|  3|  480", "2.250000 s"]
    # a bar is 4 beats: bar 2 starts at 3.0 s; the tempo falls to 60 BPM at 4.0 s, so beat 3 of bar 2 starts there and beat 4 at 5.0 s
    assert counters(host, 3.0)[0] == "2|  1|    0"
    assert counters(host, 4.0)[0] == "2|  3|    0"
    assert counters(host, 4.5)[0] == "2|  3|  480"
    assert counters(host, 5.0) == ["2|  4|    0", "5.000000 s"]
    # before bar 1 the counter stays at 1| 1| 000, as the page does with a map
    assert counters(host, 0.5)[0] == "1|  1|    0"


def test_the_bar_ruler_is_drawn_and_the_seconds_ruler_stays_below(host):
    give_map(host, MAP)
    host.evaluate("() => setView(0, 12)")
    idle(host)
    assert host.evaluate("() => TM.vis.beats") is True
    ink = host.evaluate("""() => { const c = document.querySelector('#mapRulers .mrow[data-ruler="beats"] canvas'), d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
      let n = 0; for (let i = 3; i < d.length; i += 4) if (d[i] > 0) n++; return n; }""")
    assert ink > 50, "the bar ruler has bar lines and numbers"
    ink2 = host.evaluate("""() => { const c = document.getElementById('ruler'), d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
      let n = 0; for (let i = 3; i < d.length; i += 4) if (d[i] > 0) n++; return n; }""")
    assert ink2 > 50, "the ruler in seconds is still there"
    # the bar lines stand where the grid says: bar 1 at 1.0 s, bar 2 at 3.0 s, bar 3 at 6.0 s (the tempo falls at 4.0 s)
    bars = host.evaluate("() => tmGrid().bars.slice(0, 3)")
    assert [round(b, 6) for b in bars] == [1.0, 3.0, 6.0]


def test_a_tempo_change_of_the_host_is_followed_without_a_new_project(host):
    give_map(host, MAP)
    assert counters(host, 5.0)[0] == "2|  4|    0"
    faster = dict(MAP, steps=[])   # no tempo change any more: 120 BPM all the way
    give_map(host, faster)
    # 5.0 s is 4.0 s after bar 1 = 8 beats = bar 3 beat 1
    assert counters(host, 5.0)[0] == "3|  1|    0"
    give_map(host, None)
    assert host.evaluate("() => [TM.map, counterMode()]") == [None, "seconds"]
    assert counters(host, 5.0)[0] == "5.000000 s"


def test_the_event_plugin_tempo_moves_the_bars_with_no_change_of_the_rows(host):
    """#1012: the host changes its tempo and no clip: the plugin sends only plugin-tempo. The page reads the map again."""
    # the listeners that HT.init registers, taken with no second pull of the rows (a pull reads the map too)
    host.evaluate("""() => { const listen = B.listen, pull = HT.pull, got = {}; B.listen = (n, cb) => { got[n] = cb; return Promise.resolve(() => {}); };
      HT.pull = () => Promise.resolve(false); HT.ready = false; HT.init(); B.listen = listen; HT.pull = pull; window.__on = got; }""")
    give_map(host, MAP)
    host.evaluate("() => setView(0, 12)")
    idle(host)
    host.evaluate("m => { window.__map = m; B.hostTransport.tempoMap = async () => window.__map; }", dict(MAP, bpm=90, steps=[]))
    ruler = "() => document.querySelector('#mapRulers .mrow[data-ruler=\"beats\"] canvas').toDataURL()"
    drawn = host.evaluate(ruler)
    assert [round(b, 3) for b in host.evaluate("() => tmGrid().bars.slice(0, 3)")] == [1.0, 3.0, 6.0]
    host.evaluate("() => window.__on['plugin-tempo']({ doc: 'd' })")
    host.wait_for_function("() => tmGrid().bars[1] > 3.5")
    idle(host)
    # 90 BPM all the way: a bar of 4 beats is 8/3 s
    assert [round(b, 3) for b in host.evaluate("() => tmGrid().bars.slice(0, 3)")] == [1.0, 3.667, 6.333]
    assert host.evaluate(ruler) != drawn, "the bar ruler is drawn again"


def test_a_clip_that_starts_later_in_the_song_has_its_hit_at_the_bar_of_the_song(host):
    """The row has a clip from source 0 s that lies at song 4.0 s; its hit at source 0.5 s is at song 4.5 s: bar 2 beat 3 and half a beat."""
    give_map(host, MAP)
    a = NAMES[0]
    host.evaluate("""a => HT.take({ gen: 1, song_end: 12, gone: [], rows: [{ id: 'q1', name: 'Drums', srcs: [a], clips: [{ src: a, a: 0, b: 6, s: 4.0, k: 1.0 }] }] })""", a)
    idle(host)
    song = host.evaluate("a => HT.songTime(a, 0.5)", a)
    assert song == 4.5
    assert counters(host, song)[0] == "2|  3|  480", "the bar of the hit is the bar of its song time, not of its source time (0.5 s: bar 1 beat 1)"
    assert counters(host, 0.5)[0] == "1|  1|    0"


def test_a_choice_of_the_user_wins_and_the_pair_goes_both_ways(host):
    give_map(host, MAP)
    assert counters(host, 2.25)[0] == "1|  3|  480"
    host.evaluate("() => exchangeCounters()")   # click on the counter: bars <-> seconds
    idle(host)
    assert counters(host, 2.25) == ["2.250000 s", "1|  3|  480"]
    host.evaluate("() => setCounter('samples')")
    idle(host)
    assert host.evaluate("() => [counterMode(), SETTINGS().ui.counterChosen]") == ["samples", True]
    assert counters(host, 2.25)[0].endswith("smp")
    host.evaluate("() => setCounter('seconds')")   # an explicit seconds stays seconds, also with a map
    idle(host)
    assert counters(host, 2.25)[0] == "2.250000 s"
    give_map(host, MAP)
    assert host.evaluate("() => counterMode()") == "seconds"


def test_the_standalone_counter_and_ruler_are_as_before(app, make_project):
    open_project(app, make_project(tracks=TRACKS, seconds=6.0))
    app.evaluate("() => { B.hostTransport = B.hostTransport || {}; B.hostTransport.tempoMap = async () => (" + str(MAP).replace("'", '"') + "); }")
    assert app.evaluate("async () => await tmHostRefresh()") is False, "without the host mode nothing reads the map of a host"
    assert app.evaluate("() => [counterMode(), counterPair('seconds'), counterPair('barsbeats')]") == ["seconds", "samples", "timecode"]
    got = counters(app, 2.25)
    assert got[0] == "2.250000 s" and got[1].endswith("smp"), got
    app.evaluate("() => setCounter('barsbeats')")
    idle(app)
    assert app.evaluate("() => [counterMode(), 'counterChosen' in SETTINGS().ui]") == ["barsbeats", False], "the saved settings of the standalone app get no new key"
    assert counters(app, 2.25)[1].endswith(" tc"), "the pair of Bars|Beats is Timecode as before"
    app.evaluate("() => { setCounter('seconds'); }")
