"""No file of a vendor SDK under a non-disclosure licence is in the repo.

The AAX SDK and the material that comes with a DAW's developer programme are confidential:
they stay outside git (AGENTS.md). This test reads every tracked file and fails on the marks
such material carries: the vendor's confidentiality notice, its copyright line, the file
names of its headers and the bundle type of its plugin format. It needs no vendor package
and no private word list, so it runs on every host and in CI.

It is the last line of defence, not the only one: tools/check_private.py (private names) and
tools/check_vendor_leak.py (copied lines) run before a push on a host that has the package.

The marks are built from parts so this file does not carry them itself.
"""
import re
import subprocess
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
VENDOR = "av" + "id"

# text marks (case-insensitive), each with the reason it is one
TEXT_MARKS = [
    (VENDOR + r"\s+propri" + "etary", "the vendor's name for its private SDK"),
    (r"confid" + r"ential\s+as\s+defined\s+in\s+the\s+developer\s+agree" + "ment", "the notice on the vendor's documents"),
    (r"copy" + r"right.{0,60}\b" + VENDOR + r"\b", "a copyright line of the vendor: a copied SDK file"),
    (r"\bthis\s+file\s+is\s+part\s+of\s+the\s+" + VENDOR + r"\b", "the header comment of an SDK file"),
]
# path marks, on the path of a tracked file
PATH_MARKS = [
    (r"\.aax" + r"plugin(/|$)", "a built plugin bundle of the vendor's format"),
    (r"(^|/)AAX" + r"_[^/]*\.(h|hpp|cpp|mm|r)$", "the file name pattern of the vendor's SDK sources"),
    (r"(^|/)aax" + r"[-_]sdk", "an unpacked SDK folder"),
    (r"(^|/)Non" + r"Public(/|$)", "the folder of the vendor's private headers"),
]
BINARY = re.compile(rb"\x00")


def tracked():
    out = subprocess.run(["git", "ls-files", "-z"], cwd=REPO, capture_output=True, check=True).stdout
    return [p for p in out.decode("utf-8").split("\x00") if p]


def text_hits(text):
    return [why for pat, why in TEXT_MARKS if re.search(pat, text, re.IGNORECASE)]


def path_hits(path):
    return [why for pat, why in PATH_MARKS if re.search(pat, path)]


def test_no_tracked_file_carries_a_mark_of_vendor_material():
    files = tracked()
    assert len(files) > 500, "git ls-files gave too few files: the test cannot see the repo"
    found, read = [], 0
    for rel in files:
        for why in path_hits(rel):
            found.append(f"{rel}: path: {why}")
        p = REPO / rel
        try:
            data = p.read_bytes()
        except OSError:
            continue  # a deleted file of the working tree, a broken link
        if BINARY.search(data[:8192]):
            continue
        read += 1
        for why in text_hits(data.decode("utf-8", errors="ignore")):
            found.append(f"{rel}: text: {why}")
    assert read > 500, f"only {read} text files read: the test cannot see the repo"
    assert found == [], "vendor material in the repo:\n" + "\n".join(found)


def test_every_mark_fires_on_a_planted_sample():
    """A filter that cannot fire says 'nothing found' in the same words as 'nothing wrong'."""
    samples = [
        "Part of the " + VENDOR.capitalize() + " Propri" + "etary Audio SDK.",
        "Information in this document is confid" + "ential as defined in the developer agree" + "ment",
        " * Copy" + "right 2014-2025 " + VENDOR.capitalize() + " Technology, Inc.",
        "// This file is part of the " + VENDOR.capitalize() + " AAX SDK.",
    ]
    for (pat, why), sample in zip(TEXT_MARKS, samples, strict=True):
        assert re.search(pat, sample, re.IGNORECASE), why
    paths = [
        "build/DrumSpike.aax" + "plugin/Contents/Info.plist",
        "third_party/Interfaces/AAX" + "_IEffectParameters.h",
        "vendor/aax" + "-sdk-2-9-0/README.md",
        "vendor/sdk/Non" + "Public/x.h",
    ]
    for (pat, why), sample in zip(PATH_MARKS, paths, strict=True):
        assert re.search(pat, sample), why


def test_own_text_about_the_vendor_is_no_mark():
    """Naming the DAW, the plugin format or the vendor in own words must stay possible."""
    for own in [
        "Pro Tools is a trademark of " + VENDOR.capitalize() + " Technology, Inc.",
        "The AAX build of the plugin is made by the wrapper.",
        "Copyright 2003-2011 David Schultz",
        "plugins/ara/src/aax_codes.rs",
        "plugins/ara/patches/clap-wrapper-0.18.0-aax-transport.patch",
    ]:
        assert text_hits(own) == [] and path_hits(own) == [], own
