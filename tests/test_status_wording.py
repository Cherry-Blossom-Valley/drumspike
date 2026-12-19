"""#691: one register for the status line and one button order for the dialogs.

Every setMsg literal of the scoped files of static/ starts with a capital letter (or with an
interpolation, whose value is a track name or a count), says the result in at most 12 words and
carries no key hint (key hints belong to tooltips). A ${...} interpolation counts as one word (shown as @ in the report).
A message that is not a literal (a variable, a call) is not read. The files of other tickets
(tracks.js, inspector.js, ...) are not in SCOPED yet: the list grows when their wording moves.

Every askConfirm button list is written in the page order: Cancel first, the primary choice last.
The runtime (util.js confirmButtonOrder) makes the same order for any list; the e2e test
tests/e2e_app/test_dialog_order.py shows it in the browser."""
import re
from pathlib import Path

import pytest

STATIC = Path(__file__).resolve().parent.parent / "static"
SCOPED = ["analysis.js", "session.js", "files.js", "learn.js", "commands.js", "agent.js", "export.js", "edit.js", "status.js", "util.js"]
MAX_WORDS = 12
CALL = re.compile(r"\bsetMsg(?:Bg|Lvl)?\(\s*")
KEY_HINT = re.compile(r"(?:Cmd|Ctrl|Control|Shift|Alt|Option)\s*\+|\bCmd\b|\bEscape\b|\b[Pp]ress \w|\b[A-Z]:\s|\bwith K\b|\bTab moves\b|\bE zooms\b")


def literal_end(s, i):
    """Index after the string literal that starts at s[i], or -1. Template literals may nest ${...} with strings and templates."""
    q = s[i]
    if q in "\"'":
        j = i + 1
        while j < len(s) and s[j] != q:
            j += 2 if s[j] == "\\" else 1
        return j + 1
    if q != "`":
        return -1
    j = i + 1
    while j < len(s):
        c = s[j]
        if c == "\\":
            j += 2
        elif c == "`":
            return j + 1
        elif c == "$" and s[j + 1:j + 2] == "{":
            j = expr_end(s, j + 2)
        else:
            j += 1
    return -1


def expr_end(s, j):
    depth = 1
    while j < len(s) and depth:
        c = s[j]
        if c in "\"'`":
            j = literal_end(s, j)
            continue
        depth += (c == "{") - (c == "}")
        j += 1
    return j


def message_literals(text):
    """(line, text with each ${...} replaced by the word 'X') of every setMsg first argument that is a plain literal."""
    out = []
    for m in CALL.finditer(text):
        i = m.end()
        if i >= len(text) or text[i] not in "\"'`":
            continue
        e = literal_end(text, i)
        if e < 0:
            continue
        body, parts, k = text[i + 1:e - 1], [], 0
        while k < len(body):
            if text[i] == "`" and body.startswith("${", k):
                k2 = expr_end(body, k + 2)
                parts.append("\x00")
                k = k2
            else:
                parts.append(body[k])
                k += 1
        # the literal must be the whole argument: a "+" after it makes a built text, not read here
        rest = text[e:e + 3].lstrip()
        if rest.startswith("+"):
            continue
        out.append((text.count("\n", 0, i) + 1, "".join(parts)))
    return out


def problems(text):
    bad = []
    for line, lit in message_literals(text):
        plain = lit.replace("\x00", "@")
        if not lit:
            continue   # setMsg(""): the line is emptied, there is no message to judge (#771)
        first = lit[:1]
        if not (first == "\x00" or first.isupper()):
            bad.append((line, "starts with a lower case letter", plain))
        if len(plain.split()) > MAX_WORDS:
            bad.append((line, f"more than {MAX_WORDS} words ({len(plain.split())})", plain))
        if KEY_HINT.search(plain):
            bad.append((line, "key hint", plain))
    return bad


def test_every_scoped_message_follows_the_register():
    seen = bad = 0
    found = []
    for name in SCOPED:
        text = (STATIC / name).read_text()
        seen += len(message_literals(text))
        for line, why, plain in problems(text):
            found.append(f"{name}:{line}: {why}: {plain}")
    print(f"status wording: {seen} literals read in {len(SCOPED)} files, {len(found)} problems")
    assert seen > 100, "the check read too few messages"
    assert not found, "\n".join(found)


@pytest.mark.parametrize("text, why", [
    ('setMsg("lower case start")', "lower"),
    ('setMsg("One two three four five six seven eight nine ten eleven twelve thirteen")', "more than"),
    ('setMsg("Zoom kept: press E to zoom in")', "key hint"),
    ('setMsg("Saved (Cmd+S)")', "key hint"),
])
def test_the_check_fires_on_a_planted_bad_literal(text, why):
    got = problems(text)
    assert got and why in got[0][1], got


def test_a_good_literal_and_an_interpolated_start_pass():
    assert problems('setMsg("Saved")') == []
    assert problems('setMsg("")') == []   # an emptied line is no message
    assert problems("setMsg(`${trackLabel(n)} removed`)") == []
    assert problems('setMsg(`Added ${r.n} track${r.n === 1 ? "" : "s"}`, "error")') == []
    assert problems("setMsg(dynamic)") == []


def buttons_lists(text):
    """Each `buttons: [ ... ]` list of an askConfirm call as a list of '{...}' object texts."""
    out = []
    for m in re.finditer(r"buttons:\s*\[", text):
        j, depth = m.end(), 1
        while j < len(text) and depth:
            c = text[j]
            if c in "\"'`":
                j = literal_end(text, j)
                continue
            depth += (c == "[") - (c == "]")
            j += 1
        out.append((text.count("\n", 0, m.start()) + 1, re.findall(r"\{[^{}]*\}", text[m.end():j - 1])))
    return out


def button_problems(items):
    acts = [re.search(r"act:\s*\"(\w+)\"", b).group(1) for b in items]
    prim = [i for i, b in enumerate(items) if re.search(r"cls:\s*\"[^\"]*primary", b) or "cls: copyFirst ? \"primary\"" in b]
    bad = []
    if "cancel" in acts and acts.index("cancel") != 0:
        bad.append("Cancel is not first")
    if prim and "copyFirst" not in " ".join(items) and prim != [len(items) - 1]:
        bad.append("the primary button is not the last one")
    return bad


def test_every_dialog_lists_cancel_first_and_the_primary_last():
    n, found = 0, []
    for f in sorted(STATIC.glob("*.js")):
        if f.name == "util.js":
            continue
        for line, items in buttons_lists(f.read_text()):
            n += 1
            for b in button_problems(items):
                found.append(f"{f.name}:{line}: {b}")
    print(f"dialog order: {n} button lists read, {len(found)} problems")
    assert n >= 15, "the check read too few dialogs"
    assert not found, "\n".join(found)


def test_the_dialog_check_fires_on_a_planted_bad_order():
    bad = '{ act: "go", label: "Go", cls: "primary" }, { act: "cancel", label: "Cancel" }'
    items = re.findall(r"\{[^{}]*\}", bad)
    assert button_problems(items) == ["Cancel is not first", "the primary button is not the last one"]
