"""#668: the inventory of every text a user can see in the app page and the plugin page.

    uv run python tools/ui_text_inventory.py                       # Markdown to stdout
    uv run python tools/ui_text_inventory.py --format json
    uv run python tools/ui_text_inventory.py --check               # prints the count; exit 1 on 0
    uv run python tools/ui_text_inventory.py --report docs/review/ui-text-inventory.md
    uv run python tools/ui_text_inventory.py --root <dir>          # default: the repo's static/

Source: <root>/index.html and <root>/*.js. A text is found in three places:
  - the HTML: element text and the title, aria-label, placeholder and alt values;
  - the scripts: strings and template literals that go to a text sink (.textContent, .title,
    .placeholder, setAttribute("title"), a dialog call, an Error message, an object key such as
    `title:` or `hint:`), and every other literal that reads like a sentence (two words or more);
  - HTML inside a template literal (innerHTML): the same rules as the HTML file.
Code strings are not listed: selectors, ids, CSS classes and CSS text, paths, URLs, event
names, keys, SVG path data and single lower-case tokens. The scan is a heuristic over the
source text (no JS parser): it errs towards listing a text, and the planted-fixture test pins
what it must find and what it must skip.

Per text: file, line, kind (label, tooltip, hint, status, confirm, other), word count, area
(`plugin` for deliver.js, followstrip.js and host*.js, else `shared`) and `always`: true when
the text is on the page without a user action (not a tooltip, a dialog, a status line or an
element that starts hidden). "Always" is a reading of the source, not a screenshot.
"""
import argparse
import json
import re
import sys
from collections import Counter, defaultdict
from html.parser import HTMLParser
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_STATIC = ROOT / "static"

KINDS = ("label", "tooltip", "hint", "status", "confirm", "other")
PLUGIN_FILES = ("deliver.js", "followstrip.js")
HTML_USER_ATTRS = ("title", "aria-label", "placeholder", "alt")
VOID_TAGS = frozenset("area base br col embed hr img input link meta param source track wbr".split())
SKIP_HTML_TAGS = frozenset(("script", "style", "svg", "template", "title"))
OVER_WORDS = 8     # the "too long for an always-on text" line of the report
LONGEST = 60

# --- the script scanner ------------------------------------------------------------------

REGEX_PREV = set("(,=:[!&|?{};+-*%<>~^")
REGEX_WORDS = ("return", "typeof", "case", "in", "of", "delete", "void", "throw")


def _unescape(raw):
    def one(m):
        c = m.group(1)
        if c in "nrt":
            return " "
        if c == "u" and m.group(2):
            try:
                return chr(int(m.group(2).strip("{}"), 16))
            except ValueError:
                return ""
        if c == "x" and m.group(2):
            return chr(int(m.group(2), 16))
        return c
    return re.sub(r"\\(u\{[0-9a-fA-F]+\}|u[0-9a-fA-F]{4}|x[0-9a-fA-F]{2}|.)", lambda m: one(_Esc(m)), raw, flags=re.S)


class _Esc:
    """Adapter so _unescape.one reads the escape letter and its hex digits from one group."""
    def __init__(self, m):
        body = m.group(1)
        self._c = body[0]
        self._rest = body[1:]

    def group(self, n):
        if n == 1:
            return self._c
        return self._rest or None


def scan_js(src):
    """Return the string literals of a script: dicts with start, line, quote, value, ctx.

    Comments are skipped, a regex literal is skipped, a template literal gives one literal
    (its ${...} parts replaced by {}) plus the literals inside each ${...} part."""
    out = []
    n = len(src)
    line_starts = [0]
    for m in re.finditer(r"\n", src):
        line_starts.append(m.end())

    def line_of(pos):
        lo, hi = 0, len(line_starts) - 1
        while lo < hi:
            mid = (lo + hi + 1) // 2
            if line_starts[mid] <= pos:
                lo = mid
            else:
                hi = mid - 1
        return lo + 1

    def ctx_of(pos):
        seg = src[max(0, pos - 400):pos]
        cut = seg.rfind(";")
        return seg[cut + 1:] if cut >= 0 else seg

    def scan(i, in_expr):
        depth = 0
        prev = ""          # the last significant character (regex or division decision)
        prev_word = ""
        while i < n:
            c = src[i]
            if c == "/" and i + 1 < n and src[i + 1] == "/":
                j = src.find("\n", i)
                i = n if j < 0 else j
                continue
            if c == "/" and i + 1 < n and src[i + 1] == "*":
                j = src.find("*/", i + 2)
                i = n if j < 0 else j + 2
                continue
            if c == "/" and (prev == "" or prev in REGEX_PREV or prev_word in REGEX_WORDS):
                j, in_class = i + 1, False
                while j < n and src[j] != "\n":
                    if src[j] == "\\":
                        j += 2
                        continue
                    if src[j] == "[":
                        in_class = True
                    elif src[j] == "]":
                        in_class = False
                    elif src[j] == "/" and not in_class:
                        break
                    j += 1
                i = j + 1
                prev, prev_word = ")", ""
                continue
            if c in "\"'":
                j = i + 1
                while j < n and src[j] != c and src[j] != "\n":
                    j += 2 if src[j] == "\\" else 1
                raw = src[i + 1:j]
                out.append({"start": i, "line": line_of(i), "quote": c, "value": _unescape(raw), "ctx": ctx_of(i),
                            "after": src[j + 1:j + 12]})
                i = j + 1
                prev, prev_word = c, ""
                continue
            if c == "`":
                parts, j, start = [], i + 1, i
                seg_start = j
                nested = []
                while j < n and src[j] != "`":
                    if src[j] == "\\":
                        j += 2
                        continue
                    if src[j] == "$" and j + 1 < n and src[j + 1] == "{":
                        parts.append(src[seg_start:j])
                        parts.append("{}")
                        k = _scan_expr(j + 2, nested)
                        j = k
                        seg_start = j
                        continue
                    j += 1
                parts.append(src[seg_start:j])
                value = _unescape("".join(parts))
                out.append({"start": start, "line": line_of(start), "quote": "`", "value": value, "ctx": ctx_of(start),
                            "after": src[j + 1:j + 12]})
                out.extend(nested)
                i = j + 1
                prev, prev_word = "`", ""
                continue
            if in_expr:
                if c == "{":
                    depth += 1
                elif c == "}":
                    if depth == 0:
                        return i + 1
                    depth -= 1
            if c.isspace():
                i += 1
                continue
            if c.isalnum() or c in "_$":
                m = re.compile(r"[\w$]+").match(src, i)
                prev_word = m.group(0)
                prev = "a"
                i = m.end()
                continue
            prev, prev_word = c, ""
            i += 1
        return i

    def _scan_expr(i, sink):
        """Scan a ${...} part: its literals go to `sink`; return the index after the }."""
        saved = list(out)
        before = len(out)
        k = scan(i, True)
        sink.extend(out[before:])
        del out[before:]
        assert out == saved
        return k

    scan(0, False)
    out.sort(key=lambda d: d["start"])
    return out


# --- the HTML scanner --------------------------------------------------------------------

class _HtmlTexts(HTMLParser):
    """Collect the visible texts of an HTML string: (line offset, kind, text, always)."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.found = []
        self.stack = []     # (tag, hidden, hint)
        self.skip = 0

    def _flags(self):
        hidden = any(s[1] for s in self.stack)
        hint = any(s[2] for s in self.stack)
        return hidden, hint

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        line = self.getpos()[0] - 1
        if tag in SKIP_HTML_TAGS:
            if tag != "template":
                self.skip += 1
            self.stack.append((tag, False, False))
            return
        hidden = "hidden" in a or "hidden" in (a.get("class") or "").split() or "display:none" in (a.get("style") or "").replace(" ", "")
        hint = "hint" in (a.get("class") or "").lower() or "hint" in (a.get("id") or "").lower()
        if not self.skip:
            for k in HTML_USER_ATTRS:
                v = a.get(k)
                if v and v.strip():
                    kind = "tooltip" if k in ("title", "aria-label") else "label"
                    self.found.append((line, kind, " ".join(v.split()), False))
        if tag not in VOID_TAGS:
            self.stack.append((tag, hidden, hint))

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        if tag not in VOID_TAGS and self.stack and self.stack[-1][0] == tag:
            self.handle_endtag(tag)

    def handle_endtag(self, tag):
        for i in range(len(self.stack) - 1, -1, -1):
            if self.stack[i][0] == tag:
                for s in self.stack[i:]:
                    if s[0] in SKIP_HTML_TAGS and s[0] != "template":
                        self.skip -= 1
                del self.stack[i:]
                return

    def handle_data(self, data):
        if self.skip or any(s[0] == "template" for s in self.stack):
            return
        text = " ".join(data.split())
        if not text:
            return
        hidden, hint = self._flags()
        line = self.getpos()[0] - 1
        if hint:
            kind = "hint"
        else:
            kind = "label" if word_count(text) <= 4 else "other"
        self.found.append((line, kind, text, not hidden))


def html_texts(html):
    p = _HtmlTexts()
    p.feed(html)
    p.close()
    return p.found


# --- the filters -------------------------------------------------------------------------

def word_count(text):
    return sum(1 for w in text.split() if w != "{}" and re.search(r"[A-Za-z0-9\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u024f]", w))


SINK_ASSIGN = re.compile(r"\.(textContent|innerText|title|placeholder|ariaLabel|alt|label|text)\s*\+?=\s*[^=]?[^;]*$")
SINK_SETATTR = re.compile(r"setAttribute\(\s*[\"'](title|aria-label|placeholder|alt)[\"']\s*,\s*[^;]*$")
SINK_INNER = re.compile(r"\.(innerHTML|outerHTML)\s*\+?=\s*[^;]*$|insertAdjacentHTML\(")
SINK_CALL = re.compile(r"(?:\b(?:confirm|alert|prompt|askConfirm|toast|flash|statusLine|setStatus|say|notify|showMessage)\s*\(|new Error\s*\(|\bError\s*\()[^;]*$")
SINK_KEY = re.compile(r"(?:^|[\s{,(])(title|text|label|hint|message|msg|body|detail|ok|cancel|yes|no|confirm|tip|tooltip|"
                      r"placeholder|heading|caption|help|note|why|question|sub|status|reason|name|desc|description|"
                      r"okLabel|cancelLabel|aria|ariaLabel)\s*:\s*[^:;]*$")
SKIP_CTX = re.compile(
    r"querySelector(?:All)?\(|getElementById\(|classList\.|addEventListener\(|removeEventListener\(|\.dataset\b|"
    r"\.className\b|createElement(?:NS)?\(|\.closest\(|\.matches\(|fetch\(|\bimport\b|\brequire\(|\.style\b|"
    r"console\.|new RegExp\(|\.test\(|\.match\(|\.replace\(|\.split\(|\.getAttribute\(|\.removeAttribute\(|"
    r"\.hasAttribute\(|\.postMessage\(|\.dispatchEvent\(|\bnew (?:Custom)?Event\(|localStorage|sessionStorage|"
    r"\.cssText\b|\.setProperty\(|getPropertyValue\(|\.getContext\(|\.setItem\(|\.getItem\(|\.removeItem\(|"
    r"\btypeof\b|\.includes\(|\.startsWith\(|\.endsWith\(|\.indexOf\(|\bdocument\.title\b|\.emit\(|\.on\(|\.off\(|"
    r"\.call\(|\.send\(|\.invoke\(|\.cmd\(|\bcmd\(|\bapi\(|\.post\(|\.get\(|\.put\(|\.path\b|\.href\b|\.src\b|"
    r"\.type\s*[=!]=|\.kind\s*[=!]=|\.state\s*[=!]=|\.key\s*[=!]=|\.code\s*[=!]=|[=!]==\s*$")

CODE_KEYS = re.compile(r"^(id|class|className|type|kind|key|code|cmd|command|event|selector|sel|path|url|href|src|"
                       r"icon|state|mode|role|name|tag|accept|method|action|group|section|menu|shortcut|keys|stroke|"
                       r"fill|color|font|cursor|display|position|width|height)$")


def _looks_like_code(s):
    t = s.strip()
    if not t:
        return True
    if re.match(r"^[#.\[>:*~+]", t) or "=>" in t or "://" in t or t.startswith(("/", "./", "../", "data:", "http", "--")):
        return True
    if re.search(r"\.(js|json|css|html|svg|png|wav|mid|midi|md|txt|toml|dsp|drumspike|aif|aiff|mp3|flac)\b", t) and " " not in t:
        return True
    if re.match(r"^[MmLlHhVvCcSsQqTtAaZz][\d\s.,eE+-]+[\d\s.,MmLlHhVvCcSsQqTtAaZzeE+-]*$", t) and re.search(r"\d", t):
        return True      # SVG path data
    if re.search(r"[;{}]", t) and re.search(r"[\w-]+\s*:\s*[^ ]", t):
        return True      # CSS text
    if re.match(r"^[\w-]+\s*:\s*[^ ]+$", t) and not re.search(r"[A-Z][a-z]+:\s", t):
        return True      # a one-rule CSS value
    if re.match(r"^[\w$.\-/:\[\]()=,*+@%\"']+$", t) and not re.match(r"^[A-Z][a-z]+$", t):
        return True      # a single token: id, class, key, event name, path
    if re.search(r"\b(function|return|const|let|var)\b\s*[\w({]", t) and re.search(r"[;{}()=]", t):
        return True
    toks = t.split()
    if toks and all(re.match(r"^[a-z0-9_\-]*([.#\[:][\w\-\]=\"'()]*)*$|^[>+~,]$", w) for w in toks) \
            and any(re.search(r"[.#\[:>]", w) for w in toks) and t == t.lower():
        return True      # a compound selector
    if toks and all(re.match(r"^[a-z0-9_-]+$", w) for w in toks) and len(toks) <= 3 and all(len(w) < 14 for w in toks) \
            and (re.search(r"(^|\s)(btn|tgl|hidden|on|off|active|open|mini|icon|sel|selected|disabled|busy|dim)(\s|$)", t)
                 or re.search(r"[-_]", t)):
        return True      # a class list
    if re.match(r"^(\d+(\.\d+)?|\{\})px\b", t) or re.search(r"\{\}\s*[\w.\-]+\.(wav|mid|midi|json|png|svg)$", t) \
            or re.match(r"^[a-z]+\.[\w.\-]+\s*\{\}$", t):
        return True      # a CSS font or size, a built file name, a selector
        return True      # a CSS font or size
    if re.fullmatch(r"[0-9a-f#]{3,9}", t) or re.fullmatch(r"(rgba?|hsla?)\(.*\)", t):
        return True
    if re.fullmatch(r"[\w.]+\([^)]*\)", t):
        return True
    return False


def _has_sentence(t):
    return bool(re.search(r"[A-Za-z\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u024f]{2,}[\s,.;:!?()\-]+[A-Za-z\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u024f]{2,}", t))


def _classify(ctx, value, quote):
    """The kind of a script text from the code before it (the statement so far)."""
    low = ctx.lower()
    if re.search(r"hint", low):
        return "hint"
    if re.search(r"askconfirm\s*\(|\bconfirm\s*\(|\balert\s*\(|\bprompt\s*\(", low):
        return "confirm"
    if re.search(r"new error\s*\(|\berror\s*\(|status|toast|flash|setstatus|statusline|\bsay\s*\(|notify|\bmsg\b|message", low):
        return "status"
    if SINK_SETATTR.search(ctx) and re.search(r"[\"'](title|aria-label)[\"']", ctx):
        return "tooltip"
    if re.search(r"\.(title|arialabel)\s*\+?=|\b(title|tooltip|tip|aria|arialabel)\s*:", low):
        return "tooltip"
    if re.search(r"\.placeholder\s*=|placeholder\s*:|\.label\s*=|\blabel\s*:", low):
        return "label"
    return "label" if word_count(value) <= 3 else "other"


def classify_script_text(lit):
    """None for a code string; else (kind, text, is_html)."""
    v = " ".join(lit["value"].split())
    ctx = lit["ctx"]
    if not v or not re.search(r"[A-Za-z\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u024f]", v):
        return None
    if re.match(r"^\s*:", lit.get("after", "")) and lit["quote"] != "`":
        return None      # a quoted object key
    is_html = bool(re.search(r"<[A-Za-z][^>]*>", lit["value"])) and lit["quote"] in "`\"'"
    if is_html:
        return ("html", lit["value"], True)
    sink = bool(SINK_ASSIGN.search(ctx) or SINK_SETATTR.search(ctx) or SINK_CALL.search(ctx))
    key = SINK_KEY.search(ctx)
    if key and CODE_KEYS.match(key.group(1)):
        key = None
    if SKIP_CTX.search(ctx) and not sink:
        return None
    if sink or key:
        if _looks_like_code(v) and not re.match(r"^[A-Z][A-Za-z]*$", v) and word_count(v) < 2:
            return None
        if re.match(r"^[#.\[]", v) or "://" in v:
            return None
        return (_classify(ctx, v, lit["quote"]), v, False)
    if _has_sentence(v) and not _looks_like_code(v) and re.match(r"^[A-Z\u00c0-\u00dc0-9\"'(\u2026{]", v):
        return (_classify(ctx, v, lit["quote"]), v, False)
    return None


# --- the inventory -----------------------------------------------------------------------

def area_of(name):
    return "plugin" if name in PLUGIN_FILES or (name.startswith("host") and name.endswith(".js")) else "shared"


def _entry(name, line, kind, text, always):
    return {"file": name, "line": line, "kind": kind, "words": word_count(text), "area": area_of(name),
            "always": bool(always) and kind not in ("tooltip", "status", "confirm"), "text": text}


def inventory(root):
    """All visible texts under `root`: a list of dicts, ordered by file and line."""
    root = Path(root)
    items, seen = [], set()

    def add(name, line, kind, text, always):
        text = " ".join(text.split())
        if not text or not re.search(r"[A-Za-z\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u024f]", text) or word_count(text) == 0:
            return
        if re.fullmatch(r"[\w\-]+(\.[\w\-]+)+", text):
            return      # a file name or a dotted key, not a sentence
        k = (name, line, text)
        if k in seen:
            return
        seen.add(k)
        items.append(_entry(name, line, kind, text, always))

    index = root / "index.html"
    if index.is_file():
        for off, kind, text, always in html_texts(index.read_text(encoding="utf-8")):
            add("index.html", off + 1, kind, text, always)
    for js in sorted(root.glob("*.js")):
        src = js.read_text(encoding="utf-8")
        for lit in scan_js(src):
            res = classify_script_text(lit)
            if res is None:
                continue
            kind, text, is_html = res
            if is_html:
                for off, hkind, htext, halways in html_texts(text):
                    # HTML in a script is built on a user action or a state change: conditional
                    add(js.name, lit["line"] + off, hkind, htext, halways)
            else:
                add(js.name, lit["line"], kind, text, True)
    items.sort(key=lambda d: (d["file"], d["line"], d["text"]))
    return items


# --- the report --------------------------------------------------------------------------

def _cell(text, limit=0):
    t = text.replace("|", "\\|").replace("`", "'").replace("\u2014", "-")   # the report has no em-dash (AGENTS.md)
    if limit and len(t) > limit:
        t = t[:limit - 1].rstrip() + "..."
    return t


def build_report(items, root_label="static"):
    lines = [
        "# UI text inventory",
        "",
        "Made by `tools/ui_text_inventory.py` (#668) from `%s/index.html` and `%s/*.js`. Do not edit by hand: run" % (root_label, root_label),
        "`uv run python tools/ui_text_inventory.py --report docs/review/ui-text-inventory.md`.",
        "",
        "The tool reads the source text. It lists the texts a user can see: element text, title, aria-label,",
        "placeholder and alt values, and the strings and template literals that scripts set. It skips code strings.",
        "\"Always visible\" means the text is on the page without a user action: not a tooltip, a dialog,",
        "a status line or an element that starts hidden. This is a reading of the source, not a screenshot.",
        "",
    ]
    total_words = sum(i["words"] for i in items)
    always = [i for i in items if i["always"]]
    areas = Counter(i["area"] for i in items)
    lines += ["## Totals", "",
              f"- Texts: {len(items)} ({total_words} words)",
              f"- Always visible: {len(always)} texts, {sum(i['words'] for i in always)} words",
              f"- Area: " + ", ".join(f"{a} {areas.get(a, 0)}" for a in ("shared", "plugin")),
              ""]

    per_file = defaultdict(lambda: [0, 0, 0])
    for i in items:
        r = per_file[i["file"]]
        r[0] += 1
        r[1] += i["words"]
        if i["always"]:
            r[2] += i["words"]
    lines += ["## Per file", "", "| File | Area | Texts | Words | Always-visible words |", "| --- | --- | ---: | ---: | ---: |"]
    for f, (c, w, aw) in sorted(per_file.items(), key=lambda kv: (-kv[1][2], kv[0])):
        lines.append(f"| {f} | {area_of(f)} | {c} | {w} | {aw} |")
    lines.append("")

    per_kind = defaultdict(lambda: [0, 0])
    for i in items:
        per_kind[i["kind"]][0] += 1
        per_kind[i["kind"]][1] += i["words"]
    lines += ["## Per kind", "", "| Kind | Texts | Words |", "| --- | ---: | ---: |"]
    for k in KINDS:
        c, w = per_kind.get(k, [0, 0])
        lines.append(f"| {k} | {c} | {w} |")
    lines.append("")

    longest = sorted(items, key=lambda d: (-d["words"], d["file"], d["line"]))[:LONGEST]
    lines += [f"## The {LONGEST} longest texts", "", "| Words | Kind | Where | Text |", "| ---: | --- | --- | --- |"]
    for i in longest:
        lines.append(f"| {i['words']} | {i['kind']} | {i['file']}:{i['line']} | {_cell(i['text'], 220)} |")
    lines.append("")

    over = sorted((i for i in always if i["words"] > OVER_WORDS), key=lambda d: (d["file"], d["line"]))
    lines += [f"## Always-visible texts over {OVER_WORDS} words ({len(over)})", "",
              "| Words | Kind | Where | Text |", "| ---: | --- | --- | --- |"]
    for i in over:
        lines.append(f"| {i['words']} | {i['kind']} | {i['file']}:{i['line']} | {_cell(i['text'], 260)} |")
    lines.append("")

    by_text = defaultdict(list)
    for i in items:
        if i["kind"] == "label":
            by_text[i["text"]].append(i)
    dup = sorted(((t, v) for t, v in by_text.items() if len(v) > 1), key=lambda kv: (-len(kv[1]), kv[0].lower()))
    lines += [f"## Labels that exist more than once ({len(dup)})", "", "| Label | Count | Where |", "| --- | ---: | --- |"]
    for t, v in dup:
        where = ", ".join(f"{i['file']}:{i['line']}" for i in v[:6]) + (", ..." if len(v) > 6 else "")
        lines.append(f"| {_cell(t, 80)} | {len(v)} | {where} |")
    lines.append("")
    return "\n".join(lines)


def to_json(items):
    return json.dumps(items, indent=1, ensure_ascii=False)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--root", default=str(DEFAULT_STATIC), help="the folder with index.html and *.js (default: the repo static/)")
    ap.add_argument("--format", choices=("md", "json"), default="md")
    ap.add_argument("--check", action="store_true", help="print the count of texts found; exit 1 on 0")
    ap.add_argument("--report", help="write the Markdown report to this path")
    args = ap.parse_args(argv)
    root = Path(args.root)
    items = inventory(root)
    if args.check:
        print(f"ui_text_inventory: {len(items)} texts found")
        return 0 if items else 1
    label = "static" if root.resolve() == DEFAULT_STATIC.resolve() else "<root>"
    if args.report:
        Path(args.report).write_text(build_report(items, label) + "\n", encoding="utf-8")
        print(f"ui_text_inventory: {len(items)} texts, report written to {args.report}")
        return 0 if items else 1
    print(to_json(items) if args.format == "json" else build_report(items, label))
    return 0 if items else 1


if __name__ == "__main__":
    sys.exit(main())
