"""#772: a DAW that names its tracks in a generic way (LUNA: "Drums") gets the name of the clip when the clip says what the track is.

The plugin sends `name_from: "clip"` and `daw_name` with a track, and `daw_name` with a row, when the label is a clip name. The page shows the clip
name as the label (header, Inspector), the DAW track name in the tooltip, and the role hint as an icon "Aa" (dashed frame) whose label and tooltip
say "from the clip name". A role set by hand shows "set by you" (the hint of the hand wins). Standalone shows none of it. The layout audit passes."""
import pytest

from layout_audit import arm, audit, describe
from test_host_page import FOUR, host_open
from test_layout_no_cut import settle


def rows(daw=True):
    a, b, c, d = [n for n, *_ in FOUR]
    def row(i, name, src, clip_name):
        r = {"id": i, "name": name, "srcs": [src], "clips": [{"src": src, "a": 0.0, "b": 3.0, "s": 0.0, "k": 1.0, "name": clip_name}]}
        if daw and clip_name in ("Kick In", "Snare Top"):
            r["daw_name"] = "Drums"
        return r
    return {"gen": 1, "song_end": 12.0, "gone": [], "rows": [row("q1", "Kick In", a, "Kick In"), row("q2", "Snare Top", b, "Snare Top"),
                                                             row("q3", "Drums", c, "take 4"), row("q4", d, d, None)]}


def mark_clip_names(page, payload):
    """What the plugin adds to the answer of tracks_get for the two tracks named after their clips, and the rows it sends."""
    page.evaluate("""p => { for (const [k, d] of [['Kick In', 'Drums'], ['Snare Top', 'Drums']]) { const t = S.tracks[k];
      t.name_from = 'clip'; t.daw_name = d; t.display_name = k; t.role_source = 'guess'; t.role_match = k.toLowerCase().split(' ')[0]; }
      HT.take(p); HT.paint(); }""", payload)


def test_a_track_named_after_its_clip_shows_the_clip_name_the_daw_name_and_the_clip_hint(host_app, make_project):
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("() => { document.getElementById('hostIntro')?.remove(); }")
    mark_clip_names(host_app, rows())
    head = lambda n: host_app.locator(f'.track[data-name="{n}"] .tnm')
    assert head("Kick In").inner_text() == "Kick In"
    assert head("Kick In").get_attribute("title") == "Kick In\nDAW track: Drums"
    assert head("Snare Top").get_attribute("title") == "Snare Top\nDAW track: Drums"
    assert head("Tom 1").inner_text() == "Drums" and head("Tom 1").get_attribute("title") == "Drums", "clips with no role in their names: the DAW name, no extra tooltip"
    host_app.evaluate("() => { localStorage.removeItem('dsg_ins_sec'); INSSEC.open = { ...INS_SEC_DEFAULT }; setInspector(true, false); setSelTrack('Kick In'); syncInspector(true); insSecApply(); }")
    settle(host_app)
    hint = host_app.locator("#insRoleSrc")
    assert hint.inner_text() == "Aa" and hint.get_attribute("aria-label") == "from the clip name"
    assert hint.get_attribute("title") == 'The role comes from the clip name: kick = kick. The DAW track is called "Drums".'
    assert "insIconClip" in hint.get_attribute("class") and "lyWarn" not in hint.get_attribute("class")
    assert host_app.evaluate("() => getComputedStyle(document.getElementById('insRoleSrc')).borderTopStyle") == "dashed"
    assert host_app.locator("#insName").get_attribute("title").endswith("DAW track: Drums")
    arm(host_app)
    res = audit(host_app, root="#inspector")
    assert res["checked"] >= 8 and res["findings"] == [], describe(res)
    # the role set by hand wins: the hint says so, the clip name stays the label
    host_app.evaluate("() => { S.tracks['Kick In'].role_source = 'user'; S.tracks['Kick In'].role_match = null; insRoleControls(); }")
    assert host_app.locator("#insRoleSrc").inner_text() == "set by you"
    assert host_app.locator("#insRoleSrc").get_attribute("aria-label") is None
    assert head("Kick In").inner_text() == "Kick In"


def test_a_host_with_no_clip_names_looks_as_before(host_app, make_project):
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("p => { HT.take(p); }", rows(daw=False))
    host_app.evaluate("() => { HT.paint(); setInspector(true, false); setSelTrack('Kick In'); syncInspector(true); }")
    assert host_app.evaluate("() => trackLabelTip('Kick In') === trackLabel('Kick In')")
    assert host_app.evaluate("() => HT.dawName('Kick In')") is None
    assert host_app.evaluate("() => document.getElementById('insRoleSrc').getAttribute('aria-label')") != "from the clip name"


def test_the_standalone_page_has_no_clip_name_hint(app, make_project):
    from app_support import open_project
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    app.evaluate("() => { S.tracks['Kick In'].daw_name = 'Drums'; S.tracks['Kick In'].name_from = 'clip'; }")
    assert app.evaluate("() => hostMode()") is False
    assert app.evaluate("() => trackLabelTip('Kick In')") == "Kick In", "the standalone page ignores a DAW name"
