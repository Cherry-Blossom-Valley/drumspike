"""#688: the dialogs and the Settings of static/index.html carry one line of hint, not paragraphs.

A static hint (`<p class="hint">` or `<div class="phint">` with text) has at most 12 words; the longer sentence is its tooltip
(the title attribute). The check is shown to fire on a planted paragraph."""
import re
from pathlib import Path

INDEX = Path(__file__).resolve().parent.parent / "static" / "index.html"
HINT = re.compile(r'<(p|div|span)\s+class="(?:hint|phint)(?:[^"]*)"([^>]*)>(.*?)</\1>', re.S)
MAX_WORDS = 12


def long_hints(html):
    out = []
    for _, _, inner in HINT.findall(html):
        text = re.sub(r"<[^>]+>", "", inner)
        text = re.sub(r"\s+", " ", text).strip()
        if len(text.split()) > MAX_WORDS:
            out.append(text[:60])
    return out


def test_static_hints_are_one_short_line():
    assert long_hints(INDEX.read_text()) == []


def test_the_check_finds_a_planted_paragraph():
    html = INDEX.read_text().replace("</body>", '<p class="hint">' + " word" * 20 + "</p></body>")
    assert len(long_hints(html)) == 1


def test_the_shortened_hints_keep_their_sentence_as_a_tooltip():
    html = INDEX.read_text()
    assert 'title="Manually added or moved hits are shown in magenta.' in html
    assert 'title="Lets an AI agent such as Claude Code' in html
