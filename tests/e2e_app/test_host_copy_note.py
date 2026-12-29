"""#935 (DAW plugin): a second DAW process on one project works on a separate copy, and the page says so.

The plugin adds `copy` to its states answer (plugins/ara/src/firstopen.rs) when another process holds the folder lock of the document
id in the archive (its own test: two_daw_processes_never_share_a_document_folder). static/hoststate.js only shows one short note in the
status bar, with the explanation in its tooltip."""
import pytest

from layout_audit import audit
from test_host_firstopen import K, S_, give, host, payload, row  # noqa: F401  (host is a fixture)

NOTE = "#hostCopyNote"
ROWS = [row("q1", "Kick In", "done", "Kick In: 12 hits", [K], hits=12), row("q2", "Snare Top", "done", "Snare Top: 9 hits", [S_], hits=9)]


def answer(gen, copy):
    p = payload(ROWS, "done", "All 2 tracks are ready: 21 hits.", gen=gen)
    return {**p, "copy": True} if copy else p


@pytest.mark.parametrize("size", [(1280, 800), (900, 400), (640, 360)])
def test_a_separate_copy_is_said_in_one_short_note_that_nothing_cuts_or_overlaps(host, size):
    host.set_viewport_size({"width": size[0], "height": size[1]})
    give(host, answer(1, False))
    assert host.locator(NOTE).count() == 0
    give(host, answer(2, True))
    give(host, answer(3, True))
    note = host.locator(NOTE)
    assert note.count() == 1 and note.is_visible()
    assert len(note.text_content().split()) <= 8
    assert "separate copy" in note.get_attribute("title") and note.locator("button").count() == 0
    res = audit(host)
    assert res["findings"] == [], res["findings"]
    give(host, answer(4, False))
    assert host.locator(NOTE).count() == 0
