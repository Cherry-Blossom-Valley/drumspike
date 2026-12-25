"""#914: "Hits from" and "Own detection" on a DAW row act on every audio file of the row, all files or none.

The row holds Kick In and Kick Sub; Kick Out is a second row and the leader."""
from app_support import inspect_track
from row_hunt_support import build
from test_host_learn_row import analyse, sens150, take
from test_host_page import host_open
from test_host_row_atomic import SAID, idle, plant, stored

A, B, LEAD = "Kick In", "Kick Sub", "Kick Out"


def rows():
    clip = lambda n, s: {"src": n, "a": 0.0, "b": 6.0, "s": s, "k": 1.0}
    return {"gen": 1, "song_end": 30.0, "gone": [], "rows": [
        {"id": "q1", "name": "Drums", "srcs": [A, B], "clips": [clip(A, 0.0), clip(B, 10.0)]},
        {"id": "q2", "name": "Lead", "srcs": [LEAD], "clips": [clip(LEAD, 20.0)]}]}


def open_row(page, make_project, tmp_path):
    host_open(page, build(make_project, tmp_path, [A, B, LEAD]))
    take(page, rows())
    analyse(page)
    sens150(page)
    for n in (A, B):
        page.evaluate("n => edCall(n, () => ({ ops: [{ op: 'velocity', index: 0, v: 33, edited: true }, { op: 'review', index: 1, reviewed: true }] }))", n)
    idle(page)
    inspect_track(page, A)
    return page.evaluate("() => S.sid")


def choose(page, value):
    page.evaluate("v => { const f = document.querySelector('#insParams .pFollow'); f.value = v; f.dispatchEvent(new Event('change')); }", value)


def follows(page, sid):
    """What the service holds for the two files of the row."""
    return page.evaluate("async ([sid, ns]) => { const t = (await B.tracks(sid)).tracks; return ns.map(n => t[n].follows || null); }", [sid, [A, B]])


def close_row(page):
    page.evaluate("() => { HT.rows = []; HT.gen = 0; HT.rebuild(); HT.paint(); }")


def test_hits_from_and_own_detection_act_on_every_file_of_the_row(host_app, make_project, tmp_path):
    page = host_app
    sid = open_row(page, make_project, tmp_path)
    assert follows(page, sid) == [None, None]
    choose(page, LEAD)
    page.wait_for_function("() => /follows .*: \\d+ hits/.test(document.querySelector('#stMsg').textContent)")
    assert follows(page, sid) == [LEAD, LEAD]
    assert page.evaluate("ns => ns.map(n => S.tracks[n].follows)", [A, B]) == [LEAD, LEAD]
    lead = page.evaluate("n => S.events[n].map(e => e.t)", LEAD)
    assert lead and all(page.evaluate("n => S.events[n].map(e => e.t)", n) == lead for n in (A, B))
    choose(page, "")
    page.wait_for_function("() => document.querySelector('#stMsg').textContent.includes('own detection (re-analyze')")
    assert follows(page, sid) == [None, None]
    close_row(page)


def test_the_list_of_leaders_offers_no_file_of_the_same_row(host_app, make_project, tmp_path):
    page = host_app
    open_row(page, make_project, tmp_path)
    assert page.evaluate("() => [...document.querySelectorAll('#insParams .pFollow option')].map(o => o.value)") == ["", LEAD]
    menu = page.evaluate("n => { setSelTrack(n); return hostMenuModel().flatMap(g => g.items).filter(i => i.id === 'follow').map(i => i.arg.name); }", A)
    assert menu == [LEAD]
    close_row(page)


def test_a_refused_file_leaves_the_follow_and_the_hits_of_every_file(host_app, make_project, tmp_path):
    page = host_app
    sid = open_row(page, make_project, tmp_path)
    before = stored(page, sid)
    plant(page, "setFollow")
    choose(page, LEAD)
    page.wait_for_function("s => document.querySelector('#stMsg').textContent === s", arg=SAID)
    idle(page)
    assert page.evaluate("() => window.__refusals") == 1
    assert follows(page, sid) == [None, None]
    assert stored(page, sid) == before                                   # hits, the hand velocity and the confirmation of both files
    assert page.evaluate("ns => ns.map(n => S.tracks[n].follows || null)", [A, B]) == [None, None]
    assert page.evaluate("() => document.querySelector('#insParams .pFollow').value") == ""
    page.evaluate("() => window.__lift()")
    close_row(page)
