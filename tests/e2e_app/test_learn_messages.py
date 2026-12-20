"""#823: a Learn step says one short line in the status line, the explanation is the tooltip of the line.

The result comes first, in a few words ("Kick In: 1 hit learned"), at most one next step follows ("Re-analyze to apply"), the track name
stands once, no brackets inside brackets, and a failure stays in the line. The reasons, the counts and the hints are the tooltip. The test
goes through the Learn steps of the page (K, Shift+K, a K-add on a missed hit, Forget Examples) on generated audio and checks, at 1280 px,
that the line is whole (no ellipsis, nothing cut) and that the tooltip holds the explanation. A planted run with the old sentence proves
that the check can fail. Screenshots, standalone and in a DAW at 1280 and 640 px: $DRUMSPIKE_SHOT_DIR (default test-shots/)."""
import re

from app_support import shot_dir
from test_host_learn_row import A, REAL, host, mark as host_mark, plain  # noqa: F401  (fixtures)
from test_learn import lrn, js, learn_of, settled  # noqa: F401  (fixture)

OLD = ("learned 1 hit (1 learn, 0 forget) (the filter applies on the next Re-analyze: no kept detection for Kick In: re-analyze it once) "
       "Learn filter off: Shift+K on an unwanted hit or tick Filter to use it")
MAX_CHARS = 70
MAX_SHARE = 0.5


def read(page):
    """The line of the status bar, its tooltip, and whether the bar cuts something. The line grows with its text and pushes the
    info line, so a long line cuts the info line (or itself): any item of the bar that is wider than its box counts as a cut, and the
    line must leave room for the info line (at most MAX_SHARE of the bar)."""
    return page.evaluate("""() => { const e = document.getElementById('stMsg'), bar = document.getElementById('statusbar');
      const cut = [...bar.querySelectorAll('*')].filter(x => x.offsetParent !== null && x.scrollWidth > x.clientWidth + 1 && getComputedStyle(x).overflow !== 'visible')
        .map(x => x.id || x.className);
      const rg = document.createRange(); rg.selectNodeContents(e);   // the width of the text, not of the box (the box grows to the free space)
      return { text: e.textContent, tip: e.title, cut: cut.length > 0 || bar.scrollWidth > bar.clientWidth + 1, items: cut,
               share: rg.getBoundingClientRect().width / bar.clientWidth }; }""")


def problems(m, want_more=True):
    """What is wrong with one Learn message: the line must be short and whole, the tooltip must hold it and more."""
    out = []
    if m["cut"]:
        out.append(f"the bar cuts a text (ellipsis): {m['items']}")
    if m["share"] > MAX_SHARE:
        out.append(f"the line takes {m['share']:.0%} of the bar, {MAX_SHARE:.0%} at most: it pushes the info line out")
    if len(m["text"]) > MAX_CHARS:
        out.append(f"the line has {len(m['text'])} characters, {MAX_CHARS} at most")
    if re.search(r"\([^)]*\(", m["text"]):
        out.append("a bracket inside a bracket")
    if "#" in m["text"]:
        out.append("a ticket word")
    if want_more and not (m["tip"].startswith(m["text"]) and len(m["tip"]) > len(m["text"])):
        out.append("the tooltip does not hold the line and its explanation")
    return out


def test_every_learn_step_says_one_short_line_and_the_tooltip_has_the_explanation(lrn):
    page, sid, _ = lrn
    page.set_viewport_size({"width": 1280, "height": 800})
    steps = {
        "K on a hit": "() => { S.sel = { track: 'Kick In', index: 2 }; LN.sel = null; learnMark('this'); }",
        "Shift+K on a hit": "() => { S.sel = { track: 'Kick In', index: 3 }; LN.sel = null; learnMark('not'); }",
        "K on a missed hit": "() => { LN.sel = { track: 'Kick In', t0: 4.4, t1: 4.45 }; S.sel = null; learnMark('this'); }",
        "Forget Examples": "() => { learnForget(); }",
    }
    for what, call in steps.items():
        js(page, call)
        settled(page)
        m = read(page)
        assert not problems(m), (what, m, problems(m))
        assert m["text"].startswith("Kick In: ") and m["text"].count("Kick In") == 1, (what, m["text"])   # the result first, the track once
    # a step that the filter refuses: one next step in the line, the reason in the tooltip
    js(page, steps["K on a hit"])
    settled(page)
    m = read(page)
    assert "Re-analyze to apply" in m["text"] and "no kept detection" in m["tip"], m
    assert m["text"].count(". ") <= 1, ("at most one next step", m["text"])


def test_the_check_fails_with_the_old_sentence(lrn):
    page, sid, _ = lrn
    page.set_viewport_size({"width": 1280, "height": 800})
    js(page, "t => setMsg(t)", OLD)
    m = read(page)
    found = problems({**m, "tip": m["text"]})
    assert any("takes" in p for p in found) and any("characters" in p for p in found), (found, m)


def shoot(page, name):
    out = shot_dir(name)
    out.parent.mkdir(parents=True, exist_ok=True)
    clip = page.evaluate("() => { const r = document.getElementById('statusbar').getBoundingClientRect(); return { x: 0, y: r.top, width: innerWidth, height: r.height }; }")
    page.screenshot(path=str(out), clip=clip)


def test_the_standalone_line_after_forget_this_at_1280_and_640(plain):
    for w in (1280, 640):
        plain.set_viewport_size({"width": w, "height": 800})
        host_mark(plain, A, 1.0, "Shift+K")
        m = read(plain)
        assert re.fullmatch(rf"{re.escape(A)}: Forget This, \d+ hits? out", m["text"]), m   # the short form; "on 1 hit" is the tooltip
        assert "Forget This on 1 hit" in m["tip"], m
        assert "stMsg" not in m["items"] and m["text"].endswith(" out"), (w, m)   # #823: the line is whole at 640 px too
        if w == 1280:
            assert not problems(m), (m, problems(m))
        shoot(plain, f"learn-line-standalone-{w}.png")
        plain.evaluate("() => undo()")
        plain.evaluate("() => DSLearn.idle()")


def test_the_plugin_line_after_forget_this_at_1280_and_640(host):
    for w in (1280, 640):
        host.set_viewport_size({"width": w, "height": 800})
        host_mark(host, A, 1.0, "Shift+K")
        m = read(host)
        assert re.fullmatch(r"Drums: Forget This, \d+ hits? out", m["text"]), m
        assert "Forget This on 1 hit" in m["tip"], m
        assert "audio file 1:" in m["tip"] and "audio file 2:" in m["tip"], m["tip"]   # the counts of the files are the tooltip
        assert "stMsg" not in m["items"] and m["text"].endswith(" out"), (w, m)   # #823: the line is whole at 640 px too
        if w == 1280:
            assert not problems(m), (m, problems(m))
        shoot(host, f"learn-line-plugin-{w}.png")
        host.evaluate("() => undo()")
        host.evaluate("() => DSLearn.idle()")
