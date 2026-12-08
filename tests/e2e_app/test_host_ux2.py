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
    assert host.inner_text(f'.track[data-name="{NAMES[0]}"] .thead .tnote') == "kick · E1 (40)", "note 40 is E1"


def test_the_section_track_is_open_by_default_in_a_daw_and_a_saved_choice_wins(host_app):
    assert host_app.evaluate("() => { localStorage.removeItem('dsg_ins_sec'); INSSEC.open = { ...INS_SEC_DEFAULT }; insSecLoad(); return INSSEC.open.track; }") is True
    assert host_app.evaluate("() => { localStorage.setItem('dsg_ins_sec', JSON.stringify({ track: false })); INSSEC.open = { ...INS_SEC_DEFAULT }; insSecLoad(); return INSSEC.open.track; }") is False
    host_app.evaluate("() => { localStorage.removeItem('dsg_ins_sec'); INSSEC.open = { ...INS_SEC_DEFAULT }; insSecLoad(); }")


def test_the_standalone_row_header_and_inspector_are_as_before(app, make_project):
    open_project(app, make_project(tracks=TRACKS, seconds=6.0))
    app.evaluate("() => { localStorage.removeItem('dsg_ins_sec'); INSSEC.open = { ...INS_SEC_DEFAULT }; insSecLoad(); setInspector(false, false); }")
    app.click(f'.track[data-name="{NAMES[1]}"] .thead .tnote')
    got = sections(app)
    assert got["inspector"] is False and got["focus"] != "insRoleSel" and got["trackOpen"] is False, got
    app.evaluate("() => setInspector(true, false)")
    assert app.evaluate("() => [INSSEC.open.track, document.getElementById('insHostNoteRow'), document.querySelector('#inspector .pNoteNum').closest('.insSec').dataset.sec, document.getElementById('hdInsBox')]") == [False, None, "output", None]
