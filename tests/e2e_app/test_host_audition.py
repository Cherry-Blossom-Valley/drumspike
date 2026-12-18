"""#740: hear a hit in the DAW plugin page (audition, as in Melodyne).

In host mode the audition leaves the audio group of static/state.js (HOST_ABSENT): the page sends the track and the hit window to the
plugin (B.hostAudition, the shell command plugin_host_audition) and the plugin plays the window once through its output while the DAW
stands still. While the DAW plays the page sends nothing and says so. The plugin side has its own stages (plugins/ara/check.py,
editor-audition). Here the answer of the plugin is a stand-in; the standalone audition has its own tests (test_audition.py)."""
import pytest

from test_host_page import FOUR, analyzed

STUB = """() => { window.__aud = []; window.__answer = { played: true, reason: "playing", seconds: 0.28 };
  B.hostAudition = async o => { window.__aud.push(o); return window.__answer; }; }"""


@pytest.fixture
def host(host_app, make_project):
    analyzed(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate(STUB)
    yield host_app
    host_app.evaluate("() => { SETTINGS().ui.auditionTab = false; S.playing = false; }")


def pick(page, track="Kick In", index=1):
    return page.evaluate("([n, i]) => { S.sel = { track: n, index: i }; return S.events[n][i].t; }", [track, index])


def test_audition_hit_sends_the_hit_window_of_the_track_to_the_plugin(host):
    t = pick(host)
    host.evaluate("() => { setMsg(''); audition(false); }")
    host.wait_for_function("() => window.__aud.length === 1")
    o = host.evaluate("() => window.__aud[0]")
    assert o["track"] == "Kick In"
    assert o["start"] == pytest.approx(max(0.0, t - 0.030), abs=1e-9) and o["end"] == pytest.approx(t + 0.250, abs=1e-9)
    host.wait_for_function("() => /^audition /.test(document.querySelector('#stMsg').textContent)")
    assert host.evaluate("() => DSAudition.state().on") is False   # the page's own audition state stays off: the plugin plays it
    assert not [c for c in host.invokes if c.startswith("transport_")]


def test_the_shift_key_and_a_range_play_once_and_the_page_does_not_loop(host):
    pick(host)
    host.evaluate("() => audition(true)")
    host.wait_for_function("() => window.__aud.length === 1")
    assert host.evaluate("() => DSAudition.state().loop") is False and host.evaluate("() => DSAudition.state().win") is None


def test_while_the_daw_plays_the_page_sends_nothing_and_says_so(host):
    pick(host)
    host.evaluate("() => { S.playing = true; setMsg(''); audition(false); }")
    host.wait_for_function("() => document.querySelector('#stMsg').textContent === 'the DAW plays: no preview'")
    assert host.evaluate("() => window.__aud.length") == 0


def test_the_plugin_refusal_is_said_in_a_few_words(host):
    pick(host)
    for reason, text in (("daw-playing", "the DAW plays: no preview"), ("no-audio", "audition: the audio is not read yet")):
        host.evaluate("([r]) => { window.__answer = { played: false, reason: r, seconds: 0 }; setMsg(''); audition(false); }", [reason])
        host.wait_for_function("t => document.querySelector('#stMsg').textContent === t", arg=text)


def test_audition_on_tab_plays_the_hit_that_tab_steps_to_but_not_while_the_daw_plays(host):
    host.evaluate("() => { setAuditionTab(true); }")
    assert host.evaluate("() => SETTINGS().ui.auditionTab") is True
    host.evaluate("() => document.activeElement && document.activeElement.blur()")
    host.keyboard.press("Tab")
    host.wait_for_function("() => window.__aud.length === 1")
    sel = host.evaluate("() => S.sel")
    o = host.evaluate("() => window.__aud[0]")
    assert o["track"] == sel["track"]
    host.evaluate("() => { S.playing = true; }")
    host.keyboard.press("Tab")
    host.wait_for_function("() => S.sel.index !== %d || S.sel.track !== '%s'" % (sel["index"], sel["track"]))
    assert host.evaluate("() => window.__aud.length") == 1   # the DAW plays: the Tab step plays no preview


def test_the_audition_controls_are_in_the_page_in_a_daw_and_the_tooltip_has_no_settings_entry(host):
    assert host.locator("#auditionTabBtn").is_hidden(), "#744: the strip keeps 8 controls; Audition on Tab is in the host menu and on U"
    title = host.get_attribute("#auditionTabBtn", "title")
    assert "Settings" not in title and "plugin" in title
    assert host.evaluate("() => HOST_ABSENT.flatMap(g => g.menu).includes('audition') || HOST_ABSENT.flatMap(g => g.menu).includes('audition_tab')") is False
