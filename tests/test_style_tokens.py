"""#687: the page has one colour language. Every colour of a rule in `static/style.css` and
`static/shell.css` is a token of the `:root` block of `static/style.css`: no hex colour stands in a rule
outside `:root`, and a `var()` without a fallback names a token that `:root` defines."""
import re
from pathlib import Path

import pytest

STATIC = Path(__file__).resolve().parents[1] / "static"
SHEETS = ("style.css", "shell.css")
COMMENT = re.compile(r"/\*.*?\*/", re.S)
BLOCK = re.compile(r"([^{}]+)\{([^{}]*)\}")          # an innermost block: its selector, its declarations
HEX = re.compile(r"#[0-9a-fA-F]{3,8}(?![0-9A-Za-z_-])")
VAR = re.compile(r"var\(\s*(--[A-Za-z0-9_-]+)\s*\)")  # a var() without a fallback
TOKEN = re.compile(r"(--[A-Za-z0-9_-]+)\s*:")


def blocks(css):
    """(selector, declarations) of every rule; an id selector such as `#add` is no declaration, so it is no colour."""
    return [(sel.strip(), body) for sel, body in BLOCK.findall(COMMENT.sub("", css))]


def hex_outside_root(css):
    return [(sel, h) for sel, body in blocks(css) if sel != ":root" for h in HEX.findall(body)]


def root_tokens():
    css = (STATIC / "style.css").read_text(encoding="utf-8")
    return {t for sel, body in blocks(css) if sel == ":root" for t in TOKEN.findall(body)}


@pytest.mark.parametrize("sheet", SHEETS)
def test_no_rule_outside_root_has_a_hex_colour(sheet):
    found = hex_outside_root((STATIC / sheet).read_text(encoding="utf-8"))
    assert found == [], f"{sheet}: a colour of a rule is a token of :root in style.css, not a hex value: {found}"


def test_the_check_finds_a_planted_hex_colour_and_no_id_selector():
    css = ":root { --bg: #14161a; }\n/* #250: a ticket in a comment */\n#add, #fbBox { color: var(--bg); }\n"
    assert hex_outside_root(css) == []
    planted = css + "@media (min-width: 900px) { .btn:hover { background: #2b303b; border-color: var(--red, #e5534b); } }\n"
    assert hex_outside_root(planted) == [(".btn:hover", "#2b303b"), (".btn:hover", "#e5534b")]


@pytest.mark.parametrize("sheet", SHEETS)
def test_a_var_without_a_fallback_names_a_token_of_root(sheet):
    tokens = root_tokens()
    css = (STATIC / sheet).read_text(encoding="utf-8")
    unknown = sorted({v for _, body in blocks(css) for v in VAR.findall(body)} - tokens)
    assert unknown == [], f"{sheet}: var() of a token that :root does not define (the value would be empty): {unknown}"


def test_the_colour_meanings_of_687_are_tokens_and_the_warning_has_its_own_colour():
    css = (STATIC / "style.css").read_text(encoding="utf-8")
    root = next(body for sel, body in blocks(css) if sel == ":root")
    value = {t: v.strip() for t, v in re.findall(r"(--[A-Za-z0-9_-]+)\s*:\s*([^;]+);", root)}
    for token in ("--warn", "--danger", "--edited", "--playhead", "--solo", "--focus"):
        assert token in value, f"{token} is a token of :root"
    assert "--orange" not in value, "--orange had six meanings; each meaning has its own token now"
    assert value["--warn"] not in (value["--playhead"], value["--solo"]), "a warning never has the colour of the playhead or of solo"
