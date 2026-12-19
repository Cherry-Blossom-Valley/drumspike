"""#788: in a DAW a role guessed from the DAW track name shows the quiet "Aa" hint (tooltip: where the role comes from), not the yellow text
"choose the role". A track with no role guess shows the choose hint as an icon "?" with the words as tooltip and label. Standalone is unchanged
(test_track_role.py). The layout audit passes; the pictures go to the shot folder."""
from app_support import shot_dir
from layout_audit import arm, audit, describe
from test_host_page import FOUR, host_open
from test_layout_no_cut import settle


def show(page, name, role, source, match):
    page.evaluate("""([k, role, source, match]) => { const t = S.tracks[k]; t.role = role; t.role_source = source; t.role_match = match;
      localStorage.removeItem('dsg_ins_sec'); INSSEC.open = { ...INS_SEC_DEFAULT }; setInspector(true, false); setSelTrack(k); syncInspector(true); insSecApply(); }""",
                  [name, role, source, match])
    settle(page)


def snap(page, file):
    page.screenshot(path=str(shot_dir(file)))


def test_a_guessed_role_shows_the_aa_hint_and_no_guess_shows_an_icon(host_app, make_project):
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("() => { document.getElementById('hostIntro')?.remove(); }")
    hint = host_app.locator("#insRoleSrc")
    show(host_app, "Kick In", "kick", "guess", "kick")
    assert hint.inner_text() == "Aa" and hint.get_attribute("aria-label") == "from the name"
    assert hint.get_attribute("title") == "The role comes from the DAW track name: kick = kick."
    assert "insIcon" in hint.get_attribute("class") and "lyWarn" not in hint.get_attribute("class")
    assert "choose the role" not in host_app.locator("#inspector").inner_text()
    arm(host_app)
    res = audit(host_app, root="#inspector")
    assert res["checked"] >= 8 and res["findings"] == [], describe(res)
    snap(host_app, "788-guessed.png")
    show(host_app, "Tom 1", "other", "none", None)
    assert hint.inner_text() == "?" and hint.get_attribute("aria-label") == "choose the role"
    assert hint.get_attribute("title") == "The name gave no role: choose the role."
    assert "insIcon" in hint.get_attribute("class") and "lyWarn" in hint.get_attribute("class")
    assert "choose the role" not in host_app.locator("#inspector").inner_text(), "the words are a tooltip, not a text"
    arm(host_app)
    res = audit(host_app, root="#inspector")
    assert res["checked"] >= 8 and res["findings"] == [], describe(res)
    snap(host_app, "788-no-guess.png")
