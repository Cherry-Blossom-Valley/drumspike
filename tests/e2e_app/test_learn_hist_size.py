"""#887: the Learn histogram (the row Scores, in the fold Advanced) is drawn whenever it has a width: it is never left at
width 0 by a draw that ran while the fold was closed or the Inspector was hidden."""
import pytest

from app_support import menu
from test_learn_filter import NAME, idle, js, lrf, mark_hit, scores  # noqa: F401  (lrf is a fixture)

DRAWN = """() => { const c = document.querySelector('#insParams .lnHist');
  if (!c.clientWidth || c.width !== Math.round(c.clientWidth * devicePixelRatio) || !c.height) return false;
  const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
  for (let i = 3; i < d.length; i += 4) if (d[i]) return true; return false; }"""
SIZE = "() => { const c = document.querySelector('#insParams .lnHist'); return [c.clientWidth, c.width]; }"


def close_advanced(page):
    head = page.locator('#inspector .insSec[data-sec="advanced"] .insSecHead')
    if js(page, "() => !!INSSEC.open.advanced"):
        head.click()
    return head


def check_drawn(page):
    try:
        page.wait_for_function(DRAWN, timeout=5000)
    except Exception:
        pytest.fail(f"the histogram is not drawn: [clientWidth, width] = {js(page, SIZE)}")


def marked(page, t=1.0):
    mark_hit(page, t, "Shift+K")   # a Not example: the filter and the histogram are on
    idle(page)
    scores(page)


def test_histogram_drawn_after_the_fold_opens_by_click(lrf):
    page, _ = lrf
    head = close_advanced(page)
    marked(page)
    head.click()
    check_drawn(page)


def test_histogram_drawn_after_the_fold_opens_without_a_click(lrf):
    """The fold opens by the section state alone (insSecApply), as the guide's picture script does."""
    page, _ = lrf
    close_advanced(page)
    marked(page)
    assert not js(page, DRAWN)
    js(page, "() => { INSSEC.open.advanced = true; insSecApply(); }")
    check_drawn(page)


def test_histogram_drawn_after_the_hidden_inspector_shows(lrf):
    page, _ = lrf
    if not js(page, "() => !!INSSEC.open.advanced"):
        page.locator('#inspector .insSec[data-sec="advanced"] .insSecHead').click()
    menu(page, "inspector", wait=False)
    page.wait_for_function("() => !S.inspector")
    marked(page)
    assert not js(page, DRAWN)
    menu(page, "inspector", wait=False)
    page.wait_for_function("() => S.inspector")
    check_drawn(page)
