"""#652 (DAW plugin page): the second UI and UX review of the page in a DAW (host mode only).

The numbers are computed by hand, not by the code under test. The tempo map of the tests: bar 1 at song 1.0 s, 120 BPM (a beat is 0.5 s, a bar 2 s),
from song 4.0 s 60 BPM (a beat is 1 s), 4/4. So song 4.0 s is bar 2 beat 3, and song 5.0 s is bar 2 beat 4.
The standalone page keeps every text and every size: the twins at the end of each part."""
import pytest

from app_support import open_project
from test_host_page import FOUR, host_open

MAP = {"bpm": 120, "steps": [{"t": 4.0, "bpm": 60}], "meter": [4, 4], "changes": [], "bar1_s": 1.0}
NAMES = [n for n, *_ in FOUR]
HITS = [1.0, 3.0]
TRACKS = tuple((n, r, k, [{"t": t, "v": 100} for t in HITS]) for n, r, k in FOUR)


def idle(page):
    page.wait_for_function("() => !FR.raf && FR.flags === 0")


def give_map(page, tempo_map):
    page.evaluate("""async m => { B.hostTransport = B.hostTransport || {}; B.hostTransport.tempoMap = async () => m; await tmHostRefresh(); }""", tempo_map)
    idle(page)


def take(page, p):
    page.evaluate("p => HT.take(p)", p)
    idle(page)


def select(page, track, index):
    page.evaluate("([t, i]) => { S.sel = { track: t, index: i }; updateStatus(); }", [track, index])
    idle(page)


def info(page):
    return page.evaluate("""() => { const t = id => { const e = document.getElementById(id); return e ? e.textContent : null; }, vis = id => { const e = document.getElementById(id); return !!e && !e.closest('.hidden'); };
      return { bars: t('ilBars'), barsShown: vis('ilBars'), time: t('ilTime'), file: t('ilFile'), fileShown: vis('ilFile'), sample: document.getElementById('ilSample').value,
        labels: [...document.querySelectorAll('#ilFields .ilf > i')].map(e => e.textContent) }; }""")


def clips(src_clip_starts):
    """One DAW track 'Drums' of the first source, whole (6 s), at song second `s`."""
    a = NAMES[0]
    return {"gen": 1, "song_end": 12.0, "gone": [], "rows": [{"id": "q1", "name": "Drums", "srcs": [a], "clips": [{"src": a, "a": 0.0, "b": 6.0, "s": src_clip_starts, "k": 1.0}]}]}


@pytest.fixture
def host(host_app, make_project):
    host_open(host_app, make_project(tracks=TRACKS, seconds=6.0))
    yield host_app
    host_app.evaluate("() => { HT.rows = []; HT.gen = 0; HT.rebuild(); HT.paint(); S.sel = null; }")


# ---------------------------------------------------------------- finding 1: the song position of a selected hit

def test_a_selected_hit_shows_its_song_position_first_and_the_file_position_second(host):
    give_map(host, MAP)
    take(host, clips(4.0))   # the clip lies at song 4.0 s: the hit at 1.0 s of the file is at song 5.0 s
    select(host, NAMES[0], 0)
    got = info(host)
    assert got["time"] == "5.000000 s", got
    assert got["bars"] == "2| 4| 0", "song 5.0 s: bar 2 starts at 3.0 s; 4.0 s is beat 3 (the tempo falls to 60 BPM), 5.0 s is beat 4"
    assert got["file"] == "1.000000 s" and got["sample"] == "48000", "the file position is the second value and says so"
    assert got["labels"][:5] == ["Track", "Hit", "Bar", "Time", "In file"], got["labels"]
    select(host, NAMES[0], 1)   # file 3.0 s: song 7.0 s; 60 BPM from 4.0 s: 3 s = 3 beats after beat 3 of bar 2: bar 3 beat 2
    got = info(host)
    assert (got["time"], got["bars"], got["file"]) == ("7.000000 s", "3| 2| 0", "3.000000 s"), got


def test_without_a_host_map_the_info_line_has_the_song_seconds_and_no_bar(host):
    take(host, clips(4.0))
    select(host, NAMES[0], 0)
    got = info(host)
    assert got["time"] == "5.000000 s" and not got["barsShown"] and got["file"] == "1.000000 s", got


def test_a_hit_that_no_clip_holds_says_that_it_is_not_in_the_song(host):
    give_map(host, MAP)
    a = NAMES[0]   # the clip holds the file from 2.0 s on: the hit at 1.0 s is not played
    take(host, {"gen": 1, "song_end": 12.0, "gone": [], "rows": [{"id": "q1", "name": "Drums", "srcs": [a], "clips": [{"src": a, "a": 2.0, "b": 6.0, "s": 0.0, "k": 1.0}]}]})
    select(host, a, 0)
    got = info(host)
    assert got["time"] == "not in the song" and not got["barsShown"] and got["file"] == "1.000000 s", got
    select(host, a, 1)   # the hit at 3.0 s is in the clip: song 1.0 s, bar 1 beat 1
    got = info(host)
    assert (got["time"], got["bars"]) == ("1.000000 s", "1| 1| 0"), got


def test_the_standalone_info_line_is_as_before(app, make_project):
    open_project(app, make_project(tracks=TRACKS, seconds=6.0))
    select(app, NAMES[0], 0)
    got = info(app)
    assert got["time"] == "1.000000 s" and got["bars"] is None and got["file"] is None, got
    assert got["labels"][:4] == ["Track", "Hit", "Time", "Sample"], got["labels"]


# ---------------------------------------------------------------- finding 3: role and note direct

def sections(page):
    return page.evaluate("""() => ({ order: [...document.querySelectorAll('#inspector .insSec')].map(s => s.dataset.sec),
      trackOpen: document.querySelector('#inspector .insSec[data-sec="track"]').classList.contains('open'),
      noteIn: (document.querySelector('#inspector .pNoteNum') || { closest: () => null }).closest('.insSec') && document.querySelector('#inspector .pNoteNum').closest('.insSec').dataset.sec,
      boxAfter: (() => { const b = document.getElementById('hdInsBox'); return b && b.previousElementSibling && b.previousElementSibling.dataset.sec; })(),
      focus: document.activeElement && document.activeElement.id, inspector: S.inspector })""")


def test_the_row_header_text_opens_role_and_note_in_the_open_track_section(host):
    host.evaluate("() => { INSSEC.open.track = false; insSecApply(); setSelTrack(S.order[1]); setInspector(false, false); syncInspector(true); }")
    assert sections(host)["inspector"] is False
    host.click(f'.track[data-name="{NAMES[0]}"] .thead .tnote')
    host.wait_for_function("() => S.inspector === true && document.activeElement && document.activeElement.id === 'insRoleSel'")
    got = sections(host)
    assert got["trackOpen"] and got["focus"] == "insRoleSel", got
    assert host.evaluate("() => S.selTrack") == NAMES[0]
    assert got["noteIn"] == "track", "the MIDI note is next to the role, in the section Track"
    assert got["order"][0] == "track" and got["boxAfter"] == "track", "Track is first; the buttons for the defaults lie under it"
    # the same controls: a note typed in the section Track reaches the track and its header line
    host.fill('#inspector .insSec[data-sec="track"] .pNoteNum', "40")
    host.press('#inspector .insSec[data-sec="track"] .pNoteNum', "Tab")
    host.wait_for_function("n => S.tracks[n].note === 40", arg=NAMES[0])
    assert host.inner_text(f'.track[data-name="{NAMES[0]}"] .thead .tnote') == "kick · E1", "note 40 is E1 (#689: no number in brackets)"


def test_the_section_track_is_open_by_default_in_a_daw_and_a_saved_choice_wins(host_app):
    assert host_app.evaluate("() => { localStorage.removeItem('dsg_ins_sec'); INSSEC.open = { ...INS_SEC_DEFAULT }; insSecLoad(); return INSSEC.open.track; }") is True
    assert host_app.evaluate("() => { localStorage.setItem('dsg_ins_sec', JSON.stringify({ track: false })); INSSEC.open = { ...INS_SEC_DEFAULT }; insSecLoad(); return INSSEC.open.track; }") is False
    host_app.evaluate("() => { localStorage.removeItem('dsg_ins_sec'); INSSEC.open = { ...INS_SEC_DEFAULT }; insSecLoad(); }")


def test_the_standalone_row_header_and_inspector_are_as_before(app, make_project):
    open_project(app, make_project(tracks=TRACKS, seconds=6.0))
    app.evaluate("() => { localStorage.removeItem('dsg_ins_sec'); INSSEC.open = { ...INS_SEC_DEFAULT }; insSecLoad(); setInspector(false, false); }")
    app.click(f'.track[data-name="{NAMES[1]}"] .thead .tname')
    got = sections(app)
    assert got["inspector"] is False and got["focus"] != "insRoleSel" and got["trackOpen"] is True, got   # #699: Track (role and note) is open in the app too
    app.evaluate("() => setInspector(true, false)")
    assert app.evaluate("() => [INSSEC.open.track, !!document.getElementById('insHostNoteRow'), document.querySelector('#inspector .pNoteNum').closest('.insSec').dataset.sec, document.getElementById('hdInsBox')]") == [True, True, "track", None]   # #699: the note sits next to the role in the app too


# ---------------------------------------------------------------- finding 4: the rows fill the panel

GEOM = """() => { const sc = document.getElementById('lanesScroll'), rows = [...sc.querySelectorAll('.track')].filter(r => r.offsetHeight > 0);
  return { free: sc.clientHeight - parseFloat(getComputedStyle(sc).paddingBottom), scroll: sc.scrollHeight, rows: rows.map(r => r.offsetHeight), wave: rows.map(r => r.querySelector('canvas.wave').clientHeight),
    store: rows.map(r => r.querySelector('canvas.wave').height), dpr: devicePixelRatio, fill: HT.waveFill, th: S.trackHeight }; }"""


def settled(page, h):
    page.wait_for_function("h => innerHeight === h", arg=h)
    idle(page)
    page.wait_for_timeout(300)
    idle(page)
    return page.evaluate(GEOM)


@pytest.fixture
def one(host_app, make_project):
    host_app.set_viewport_size({"width": 1600, "height": 600})
    host_open(host_app, make_project(tracks=FOUR[:1], seconds=6.0))
    host_app.evaluate("() => { setTrackHeight('small', false); }")
    yield host_app
    host_app.set_viewport_size({"width": 1600, "height": 800})
    host_app.evaluate("() => { setRowHeights({}); HT.waveFill = 0; setTrackHeight('medium', false); }")


def waited(page, cond):
    """A change that the page makes after the next measure of the geometry: wait for the new state (the wait is false before the action)."""
    page.wait_for_function(cond)
    idle(page)
    return page.evaluate(GEOM)


def test_one_row_takes_the_free_height_and_stops_at_the_limit(one):
    one.set_viewport_size({"width": 1600, "height": 400})
    g = settled(one, 400)
    assert abs(g["rows"][0] - g["free"]) <= 1 and g["scroll"] == g["free"] + 5, g   # #655: 5 px of room under the last row; the row ends where the panel ends: no empty space, no scroll bar
    assert 56 < g["wave"][0] < 400 and g["store"][0] == g["wave"][0], g   # the wave lane grew; its drawing store has the same height
    # a taller window: every pixel goes to the lane up to the limit of 400 px
    one.set_viewport_size({"width": 1600, "height": 440})
    g2 = settled(one, 440)
    assert abs(g2["rows"][0] - g2["free"]) <= 1 and g2["wave"][0] - g["wave"][0] == g2["free"] - g["free"], (g, g2)
    one.set_viewport_size({"width": 1600, "height": 700})
    g3 = settled(one, 700)
    assert g3["wave"][0] == 400 and g3["rows"][0] < g3["free"], g3


def test_rows_share_the_height_and_follow_tracks_that_come_and_go(host_app, make_project):
    host_app.set_viewport_size({"width": 1600, "height": 600})
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("() => setTrackHeight('small', false)")
    g = settled(host_app, 600)
    assert len(g["rows"]) == 4 and g["scroll"] == g["free"] + 5, g
    assert 56 <= g["wave"][0] and max(g["rows"]) - min(g["rows"]) <= 1 and g["free"] - sum(g["rows"]) in range(0, 4), g   # four equal rows share the panel
    host_app.evaluate("n => hostSelHidden(n)", NAMES[2:])   # two DAW tracks leave: the other two take the room
    g2 = waited(host_app, "() => [...document.querySelectorAll('#lanesScroll .track')].filter(r => r.offsetHeight > 0).length === 2 && HT.waveFill > 0 && document.querySelector('#lanesScroll .track canvas.wave').clientHeight > " + str(g["wave"][0]))
    assert g2["wave"][0] > g["wave"][0] and g2["free"] - sum(g2["rows"]) in range(0, 3), (g, g2)
    host_app.evaluate("() => hostSelHidden([])")
    g3 = waited(host_app, "() => [...document.querySelectorAll('#lanesScroll .track')].filter(r => r.offsetHeight > 0).length === 4 && document.querySelector('#lanesScroll .track canvas.wave').clientHeight === " + str(g["wave"][0]))
    assert g3["rows"] == g["rows"], "the four rows are as before"
    host_app.set_viewport_size({"width": 1600, "height": 800})
    host_app.evaluate("() => { setRowHeights({}); HT.waveFill = 0; setTrackHeight('medium', false); }")


def test_a_row_height_of_the_user_wins(one):
    one.set_viewport_size({"width": 1600, "height": 400})
    g = settled(one, 400)
    assert g["fill"] > 56
    name = NAMES[0]
    one.evaluate("n => { setRowHeights({ [n]: 1.5 }); }", name)   # the drag of the border of the row: a factor of the Track Height (56 px small)
    g2 = waited(one, "() => HT.waveFill === 0")
    assert g2["wave"] == [84], g2   # 56 * 1.5: the fill does not touch it
    one.evaluate("() => setRowHeights({})")
    g3 = waited(one, "() => HT.waveFill > 56")
    assert g3["wave"] == g["wave"], (g, g3)


def test_the_standalone_rows_keep_the_track_height(app, make_project):
    app.set_viewport_size({"width": 1600, "height": 600})
    open_project(app, make_project(tracks=FOUR[:1], seconds=6.0))
    app.evaluate("() => setTrackHeight('small', false)")
    app.wait_for_timeout(300)
    idle(app)
    g = app.evaluate(GEOM)
    assert g["wave"] == [56] and g["fill"] == 0 and g["rows"][0] < g["free"] - 100, g
    app.set_viewport_size({"width": 1600, "height": 800})
    app.evaluate("() => setTrackHeight('medium', false)")


# ---------------------------------------------------------------- finding 5: Tempo and Meter rows off by default in a DAW

def rulers(page):
    return page.evaluate("""() => ({ vis: { ...TM.vis }, rows: [...document.querySelectorAll('#mapRulers .mrow')].filter(r => r.offsetHeight > 0).map(r => r.dataset.ruler),
      menu: [tmShown('tempo'), tmShown('meter'), tmShown('beats')] })""")


def test_tempo_and_meter_rows_are_off_by_default_in_a_daw_and_the_view_menu_brings_them_back(host):
    host.evaluate("() => { TM.ui.tempo = TM.ui.meter = TM.ui.beats = null; }")
    give_map(host, MAP)
    got = rulers(host)
    assert got["rows"] == ["beats"] and got["vis"]["tempo"] is False and got["vis"]["meter"] is False, got   # Bars|Beats stays; the seconds ruler is not one of these rows
    host.evaluate("() => tmToggleUi('tempo')")   # View > Tempo Ruler: a choice of the user is saved and wins
    idle(host)
    assert rulers(host)["rows"] == ["tempo", "beats"]
    assert host.evaluate("() => TM.ui.tempo") is True
    host.evaluate("() => { TM.ui.tempo = TM.ui.meter = null; tmApplyUi(true); }")
    assert rulers(host)["rows"] == ["beats"]


def test_a_saved_choice_to_show_the_meter_wins_in_a_daw(host):
    host.evaluate("() => { TM.ui.tempo = null; TM.ui.meter = true; }")
    give_map(host, MAP)
    assert rulers(host)["rows"] == ["meter", "beats"]
    host.evaluate("() => { TM.ui.meter = null; tmApplyUi(true); }")


def test_the_standalone_page_shows_all_three_rows_by_default(app, make_project):
    open_project(app, make_project(tracks=TRACKS, seconds=6.0))
    app.evaluate("() => { TM.ui.tempo = TM.ui.meter = TM.ui.beats = null; tmApplyUi(true); }")
    idle(app)
    assert app.evaluate("() => [...document.querySelectorAll('#mapRulers .mrow')].filter(r => r.offsetHeight > 0).map(r => r.dataset.ruler)") == ["tempo", "meter", "beats"]


# ---------------------------------------------------------------- finding 6: the count in the row header, no full-width ready line

def ready(page, hits):
    rows = [{"id": "q1", "name": "Drums", "srcs": [NAMES[0]], "state": "done", "text": f"Drums: {hits} hits", "hits": hits, "old_hits": False, "retry": False}]
    page.evaluate("p => HST.take(p)", {"gen": 1, "doc_id": "d1", "doc": {"state": "done", "text": f"The track is ready: {hits} hits.", "n": 0, "m": 1, "hits": hits, "attention": 0}, "rows": rows})
    idle(page)


@pytest.fixture
def firstopen(host):
    host.evaluate("""() => { B.hostStates = async () => null; B.hostRetry = async () => ({ ok: true, started: [], refused: [] }); HST.init(); }""")
    yield host
    host.evaluate("() => { HST.st = null; HST.gen = -1; HST.error = ''; HST.paint(); }")


def test_the_hit_count_is_in_the_row_header_and_the_ready_line_takes_no_room(firstopen):
    host = firstopen
    take(host, clips(0.0))   # one DAW track, one clip over the whole audio: both stored hits (1.0 s, 3.0 s) are in it
    assert host.text_content(f'.track[data-name="{NAMES[0]}"] .tname .hostCount') == "2 hits"
    ready(host, 2)
    box = host.evaluate("""() => { const e = document.getElementById('hstLine'), r = e.getBoundingClientRect(); return { text: e.querySelector('.hstText').textContent, state: e.dataset.state, w: r.width, h: r.height, shown: getComputedStyle(e).display !== 'none' }; }""")
    assert box["text"] == "The track is ready: 2 hits." and box["state"] == "done", box   # the plugin check reads this text and this state
    assert box["shown"] and box["h"] <= 24, "#689: the line of a ready document is a text of the status bar (it takes no row of its own)"
    assert host.evaluate("() => document.getElementById('hstLine').parentNode.id") == "statusbar"
    # an edit changes the count at once: a hit leaves the clip (the clip now ends at 2.0 s: only the hit at 1.0 s is in it)
    take(host, dict(clips(0.0), gen=2, rows=[{"id": "q1", "name": "Drums", "srcs": [NAMES[0]], "clips": [{"src": NAMES[0], "a": 0.0, "b": 2.0, "s": 0.0, "k": 1.0}]}]))
    assert host.text_content(f'.track[data-name="{NAMES[0]}"] .tname .hostCount') == "1 hit"


def test_a_line_that_is_not_ready_keeps_its_row(firstopen):
    host = firstopen
    rows = [{"id": "q1", "name": "Drums", "srcs": [NAMES[0]], "state": "analysing", "text": "Drums: analysing", "hits": 0, "old_hits": False, "retry": False}]
    host.evaluate("p => HST.take(p)", {"gen": 1, "doc_id": "d1", "doc": {"state": "analysing", "text": "Analysing: 0 of 1 track.", "n": 0, "m": 1, "hits": 0, "attention": 0}, "rows": rows})
    idle(host)
    assert host.evaluate("() => document.getElementById('hstLine').getBoundingClientRect().height") > 10


def test_the_standalone_page_has_no_count_in_the_header(app, make_project):
    open_project(app, make_project(tracks=TRACKS, seconds=6.0))
    assert app.evaluate("() => document.querySelectorAll('.hostCount, #hstLine').length") == 0


# ---------------------------------------------------------------- finding 7: the merged handle only with two or more DAW tracks

def deliver_state(ids):
    ok = {"state": "ready", "n": 1, "why": ""}
    off = {"state": "off", "n": 0, "why": "press to prepare"}
    return {"gen": 1, "rows": [{"id": i, "name": i, "srcs": [NAMES[k]], "midi": ok, "spike": off, "audio": off} for k, i in enumerate(ids)],
            "merged": ok, "used": {"spike": False, "audio": False}, "hint": "Drop at the start of the session, not at the clip"}


def menu_kinds(page):
    """#673: the kinds that the menu of the one toolbar handle offers."""
    page.locator("#dlvBar .dlvC").click()
    page.wait_for_selector("#dlvMenu .dlvKind")
    kinds = page.evaluate("() => [...document.querySelectorAll('#dlvMenu .dlvKind')].map(e => e.dataset.kind)")
    page.keyboard.press("Escape")
    return kinds


def test_the_merged_midi_handle_is_there_with_two_tracks_and_not_with_one(host):
    host.evaluate("() => { B.deliverTake = async () => ({ files: [] }); B.deliverWant = async () => null; DLV.init(); }")
    host.evaluate("p => DLV.take(p)", deliver_state(["q1"]))
    idle(host)
    assert menu_kinds(host) == ["midi", "spike", "audio"], "one DAW track: merged MIDI would be the file of MIDI"
    host.evaluate("p => DLV.take(p)", dict(deliver_state(["q1", "q2"]), gen=2))
    idle(host)
    assert menu_kinds(host) == ["midi", "merged", "spike", "audio"]
    host.evaluate("p => DLV.take(p)", dict(deliver_state(["q1"]), gen=3))
    idle(host)
    assert menu_kinds(host) == ["midi", "spike", "audio"]
    host.evaluate("() => { DLV.st = null; DLV.paint(); }")


def test_the_standalone_page_has_no_drag_handles(app, make_project):
    open_project(app, make_project(tracks=TRACKS, seconds=6.0))
    assert app.evaluate("() => document.querySelectorAll('#dlvBar, .dlvH').length") == 0


# ---------------------------------------------------------------- finding 2: one rule for the hit counts

def counts(page):
    return page.evaluate("""() => ({ sel: document.getElementById('stSel').textContent, index: document.getElementById('ilIndex').textContent,
      det: document.getElementById('insDetected').textContent, edited: document.getElementById('insEdited').textContent,
      head: (document.querySelector('.track:not(.hostMerged) .tname .hostCount') || {}).textContent, sum: document.getElementById('insHitsRow').textContent })""")


def two_files(page):
    """One DAW track 'Drums' with two audio files: the first whole at song 10 s (hits at 1.0 s and 3.0 s: song 11 s and 13 s), the second whole at song 0 s
    (hits 1.0 s and 3.0 s: song 1 s and 3 s). In song order the four hits are: file 2 @1, file 2 @3, file 1 @11, file 1 @13."""
    a, b = NAMES[:2]
    take(page, {"gen": 1, "song_end": 20.0, "gone": [], "rows": [{"id": "q1", "name": "Drums", "srcs": [a, b], "clips": [
        {"src": a, "a": 0.0, "b": 6.0, "s": 10.0, "k": 1.0}, {"src": b, "a": 0.0, "b": 6.0, "s": 0.0, "k": 1.0}]}]})
    return a, b


def test_the_hit_numbers_and_counts_of_a_daw_track_with_two_audio_files_follow_one_rule(host):
    a, b = two_files(host)
    select(host, a, 0)   # the first hit of the first file is the third hit of the DAW track in song order
    got = counts(host)
    assert got["sel"] == "Drums: hit 3/4" and got["index"] == "3/4", got
    assert got["head"] == "4 hits" and got["det"] == "4" and got["edited"] == "0" and got["sum"] == "Hits4 detected · 0 edited", got
    select(host, b, 1)
    assert counts(host)["index"] == "2/4"
    # a hit that is moved by hand counts as edited, in the same four
    host.evaluate("([a]) => { S.events[a][1].orig = S.events[a][1].t; S.events[a][1].t += 0.01; S.events[a][1].edited = true; updateStatus(); }", [a])
    idle(host)
    got = counts(host)
    assert got["det"] == "3" and got["edited"] == "1" and got["head"] == "4 hits", got


def test_a_hit_in_no_clip_is_not_counted_and_has_no_number(host):
    a = NAMES[0]
    take(host, {"gen": 1, "song_end": 20.0, "gone": [], "rows": [{"id": "q1", "name": "Drums", "srcs": [a], "clips": [{"src": a, "a": 2.0, "b": 6.0, "s": 0.0, "k": 1.0}]}]})
    select(host, a, 0)   # the hit at 1.0 s is before the clip
    got = counts(host)
    assert got["index"] == "not in the song" and got["sel"] == "Drums: hit not in the song" and got["head"] == "1 hit", got
    select(host, a, 1)
    assert counts(host)["index"] == "1/1"


def test_the_standalone_counts_are_those_of_one_audio_file(app, make_project):
    open_project(app, make_project(tracks=TRACKS, seconds=6.0))
    select(app, NAMES[0], 1)
    got = counts(app)
    assert got["sel"] == f"{NAMES[0]}: hit 2/2" and got["index"] == "2/2" and got["det"] == "2" and got["head"] is None, got


# ---------------------------------------------------------------- #655 1: the flag of the selected hit in the lane

SPY = """() => { window.__flags = []; if (!window.__fillSpy) { const f = CanvasRenderingContext2D.prototype.fillText; window.__fillSpy = f;
  CanvasRenderingContext2D.prototype.fillText = function (t, x, y, ...r) { if (this.font === '9px sans-serif' && y === 9 && /^(\\d+\\/\\d+|-)( · deactivated)?$/.test(String(t))) window.__flags.push(String(t)); return f.call(this, t, x, y, ...r); }; } }"""


def flags_after_redraw(page):
    page.evaluate("() => { window.__flags = []; invalidate(F.VIEW); }")
    idle(page)
    return page.evaluate("() => [...new Set(window.__flags)]")


def test_the_flag_of_the_selected_hit_in_the_lane_uses_the_rule_of_the_daw_track(host):
    a, b = two_files(host)
    host.evaluate(SPY)
    host.evaluate("() => { const d = S.view.t1 - S.view.t0; S.view.t0 = 0; S.view.t1 = Math.max(d, 15); invalidate(F.VIEW); }")
    idle(host)
    select(host, b, 0)   # the file that lies at song 0 s: its first hit is the first hit of the DAW track
    assert counts(host)["sel"] == "Drums: hit 1/4"
    assert flags_after_redraw(host) == ["1/4"], "the flag says what the status line says (the file alone has 2 hits)"
    select(host, a, 0)   # the other file lies at song 10 s: its first hit is the third one
    assert counts(host)["sel"] == "Drums: hit 3/4"
    assert flags_after_redraw(host) == ["3/4"]


def test_the_flag_of_the_selected_hit_on_the_standalone_page_counts_the_hits_of_the_track(app, make_project):
    open_project(app, make_project(tracks=TRACKS, seconds=6.0))
    app.evaluate(SPY)
    app.evaluate("([t]) => { S.sel = { track: t, index: 1 }; updateStatus(); invalidate(F.VIEW); }", [NAMES[0]])
    idle(app)
    app.evaluate("() => { window.__flags = []; invalidate(F.VIEW); }")
    idle(app)
    assert app.evaluate("() => [...new Set(window.__flags)]") == ["2/2"]


# ---------------------------------------------------------------- #655 2: no late layout shift of the top bar

def prepared(ids, state, gen):
    s = {"state": state, "n": 1 if state == "ready" else 0, "why": ""}
    off = {"state": "off", "n": 0, "why": "press to prepare"}
    return {"gen": gen, "rows": [{"id": i, "name": i, "srcs": [NAMES[k]], "midi": s, "spike": off, "audio": off} for k, i in enumerate(ids)],
            "merged": s, "used": {"spike": False, "audio": False}, "hint": "Drop at the start of the session, not at the clip"}


BAR_BOX = """() => { const tb = document.getElementById('topbar'), r = document.getElementById('rulerRow'), t = [...tb.children].filter(e => e.getBoundingClientRect().width > 0).pop();   /* #689: the transport is hidden in a DAW; the last visible child of the bar is the right end */
  return { bar: tb.offsetHeight, ruler: Math.round(r.getBoundingClientRect().top), right: Math.round(t.getBoundingClientRect().right), pad: parseFloat(getComputedStyle(tb).paddingRight) }; }"""


def test_the_top_bar_keeps_one_row_when_the_labels_of_the_handles_change_after_the_load(host):
    """The labels change from 'preparing...' to 'N files ready' about 1.6 s after the load. The window is as wide as the bar of the first state needs (4 px
    to spare): the later state must not widen the bar, wrap the toolbar and move the rows."""
    host.set_viewport_size({"width": 1200, "height": 700})
    host.evaluate("() => { B.deliverTake = async () => ({ files: [] }); B.deliverWant = async () => null; DLV.init(); }")
    ids = ["q1", "q2", "q3", "q4"]
    host.evaluate("p => DLV.take(p)", prepared(ids, "preparing", 7))
    idle(host)
    first = host.evaluate(BAR_BOX)
    host.set_viewport_size({"width": first["right"] + int(first["pad"]) + 4, "height": 700})
    idle(host)
    before = host.evaluate(BAR_BOX)
    assert before["bar"] < 45, f"the bar of the first state is one row: {before}"
    host.evaluate("p => DLV.take(p)", prepared(ids, "ready", 8))
    host.wait_for_function("() => document.querySelector('#dlvBar .dlvH').dataset.state === 'ready'")
    idle(host)
    after = host.evaluate(BAR_BOX)
    assert after["bar"] == before["bar"] and after["ruler"] == before["ruler"], f"the bar and the rows moved: {before} -> {after}"
    host.set_viewport_size({"width": 1280, "height": 720})
    host.evaluate("() => { DLV.st = null; DLV.paint(); }")
