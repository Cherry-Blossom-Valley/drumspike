"""#687: one colour language. Every colour of the page is a token of `:root` in static/style.css.

A rule outside `:root` in static/style.css or static/shell.css carries no hex colour (a `var(--x, #fff)` fallback
counts: the token is always defined). The check reads the declaration blocks and skips comments, so a ticket number
in a comment (#673) and an id selector are not read as colours. The planted case shows that it can fire."""
import re
from pathlib import Path

STATIC = Path(__file__).resolve().parent.parent / "static"
FILES = ["style.css", "shell.css"]
HEX = re.compile(r"#[0-9a-fA-F]{3,8}(?![0-9a-zA-Z_-])")
BLOCK = re.compile(r"([^{}]+)\{([^{}]*)\}")
TOKENS = ["--warn", "--danger", "--edited", "--playhead", "--solo"]


def hex_outside_root(css):
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    css = re.sub(r"\"[^\"]*\"|'[^']*'", '""', css)   # a string (content: "#") is not a colour
    hits = []
    for sel, body in BLOCK.findall(css):
        if sel.strip() == ":root":
            continue
        hits += [(" ".join(sel.split())[:60], h) for h in HEX.findall(body)]
    return hits


def test_no_hex_colour_outside_root():
    for f in FILES:
        assert hex_outside_root((STATIC / f).read_text()) == [], f


def test_the_check_finds_a_planted_hex():
    base = (STATIC / "style.css").read_text()
    assert hex_outside_root(base + "\n.planted { color: #abc; }") == [(".planted", "#abc")]
    assert hex_outside_root(base + "\n@media (min-width: 1px) { .p2 { border: 1px solid var(--line, #12345678); } }") == [(".p2", "#12345678")]
    assert hex_outside_root(base + "\n/* #abc in a comment */ .ok { color: var(--text); } #add { color: red; }") == []


def test_each_colour_token_has_one_value_and_the_warning_differs():
    root = re.search(r":root\s*\{(.*?)\n\}", (STATIC / "style.css").read_text(), re.S).group(1)
    val = dict(re.findall(r"(--[a-z-]+):\s*([^;]+);", root))
    for t in TOKENS:
        assert t in val, t
    assert val["--warn"] != val["--playhead"] and val["--warn"] != val["--solo"], "the warning colour is its own"
    assert "--orange" not in val


def test_a_var_without_a_fallback_names_a_token_of_root():
    """A var() of an undefined token is empty at run time. (Idea of the first attempt at #687, PR 694.)"""
    css = (STATIC / "style.css").read_text()
    root = re.search(r":root\s*\{(.*?)\n\}", css, re.S).group(1)
    tokens = set(re.findall(r"(--[A-Za-z0-9_-]+)\s*:", root))
    used = set()
    for f in FILES:
        for _, body in BLOCK.findall(re.sub(r"/\*.*?\*/", "", (STATIC / f).read_text(), flags=re.S)):
            used |= set(re.findall(r"var\(\s*(--[A-Za-z0-9_-]+)\s*\)", body))
    unknown = sorted(used - tokens - {"--spike-h", "--wave-h", "--tart-size", "--thead-w"})
    assert unknown == [], unknown
