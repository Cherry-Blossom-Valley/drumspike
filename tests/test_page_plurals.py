"""The page writes "1 track" and "2 tracks", never "1 track(s)": a count with its word comes from countOf (static/util.js)."""

import re
from pathlib import Path

STATIC = Path(__file__).resolve().parent.parent / "static"
LAZY = re.compile(r"\}\s[A-Za-z ]*[a-z]\(e?s\)")


def lazy_plurals(text):
    return [line.strip() for line in text.splitlines() if LAZY.search(line)]


def test_the_search_finds_a_lazy_plural():
    assert lazy_plurals("setMsg(`${n} track(s) left`)") and lazy_plurals("`${n} older spike file(s) in`")
    assert not lazy_plurals("if (a) { invalidateHits(s); }")


def test_no_text_of_the_page_has_a_lazy_plural():
    files = sorted(STATIC.glob("*.js"))
    assert len(files) > 20
    found = {p.name: hit for p in files if (hit := lazy_plurals(p.read_text(encoding="utf-8")))}
    assert not found, found
