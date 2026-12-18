"""#761: a tooltip in the standalone top bar, the track header and the status bar is one sentence plus its key.

Menu paths and mode lists live on the Help page (chapter 6). The cap is 90 characters; the named exceptions are listed
below with the reason. The check is shown to fire on a planted long tooltip."""
import pytest

from app_support import open_project
from test_host_page import FOUR

CAP = 90
EXCEPTIONS = {   # target -> reason
    "#stDet": "a report, not a hint: it lists the detector, the plug-in notes, the failed tracks and the bleed rule state (analysis.js showDetector)",
}

TARGETS = "#topbar [title], #statusbar [title], .thead[title], .rowResize[title], .rowEdge[title], .mcan[title], .mBtn[title]"

LONG = """(cap) => {
  const out = [];
  for (const e of document.querySelectorAll(%r)) {
    const t = e.getAttribute('title') || '';
    if (t.length > cap) out.push((e.id ? '#' + e.id : e.tagName.toLowerCase() + '.' + String(e.className).trim().split(/\\s+/).join('.')) + ' ' + t.length + ': ' + t);
  }
  return out;
}""" % TARGETS


def over_cap(app):
    app.evaluate("() => document.querySelectorAll('.thead').forEach(h => h.dispatchEvent(new MouseEvent('mouseenter')))")   # headTip is set on hover
    return [s for s in app.evaluate(LONG, CAP) if s.split(" ")[0] not in EXCEPTIONS]


@pytest.mark.parametrize("w,h", [(1316, 680), (1000, 560)])
def test_tooltips_of_the_top_bar_track_header_and_status_bar_stay_short(app, make_project, w, h):
    app.set_viewport_size({"width": w, "height": h})
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    app.click("#analyzeAllBtn")
    app.wait_for_function("() => !analysisRunning && (S.events['Kick In'] || []).length > 0", timeout=60000)
    found = over_cap(app)
    assert not found, "\n".join(found)
    # the header tip keeps the role and the note, and no menu path
    head = app.locator('.track[data-name="Kick In"] .thead')
    head.hover()
    tip = head.get_attribute("title")
    assert "MIDI note" in tip and "Drag: reorder." in tip and ">" not in tip, tip
    # the toolbar buttons keep their key in the tooltip
    for sel, key in (("#snapTgl", "(J)"), ("#followBtn", "(F"), ("#clickBtn", "(C)"), ("#auditionTabBtn", "(U)"), ("#exportAllBtn", "(Cmd+E)")):
        assert key in app.get_attribute(sel, "title"), sel
    # the menu path and the mode list are not in a tooltip (they moved to the Help page)
    for sel in ("#followBtn", "#clickBtn", "#stopBtn", "#zoomSel"):
        assert ">" not in app.get_attribute(sel, "title").replace("&gt;", ">"), sel
    # plant: a long tooltip is found (the check can fire)
    app.evaluate("() => { document.querySelector('#followBtn').title = 'x'.repeat(120); }")
    assert any(s.startswith("#followBtn 120") for s in over_cap(app))
