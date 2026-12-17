"""#743: the top bar of the host page has an icon that shows and switches "follow the DAW selection".

The icon, the menu row View > Follow the DAW Selection and the state (DSHostSel.follows()) must always agree, whichever of the two the user
clicks. The standalone page has no such icon. The 28 px height and "nothing is cut" are in test_topbar_one_height.py and test_layout_no_cut.py."""
import pytest

from app_support import open_project
from test_host_page import FOUR, host_open
from test_host_menu import group, open_menu
from test_host_selection import NAMES, payload, send, state, band

ICON = "#hostFollowSelBtn"


@pytest.fixture
def host(host_app, make_project):
    host_open(host_app, make_project(tracks=FOUR, seconds=6.0))
    host_app.evaluate("() => { DSHostSel.setFollow(true); setView(0, 6); }")
    yield host_app
    host_app.evaluate("() => { DSHostSel.setFollow(false); DSHostSel.setFollow(true); localStorage.removeItem('dsHostFollowSel'); }")


def agree(page, want):
    """The icon, the menu row and the state all say `want`."""
    icon = page.evaluate("s => { const b = document.querySelector(s); return [b.getAttribute('aria-pressed'), b.classList.contains('on')]; }", ICON)
    assert icon == [str(want).lower(), want], icon
    assert page.evaluate("() => DSHostSel.follows()") is want
    open_menu(page)
    group(page, "View")
    row = page.locator('#hostMenu [data-host="host_follow_selection"]')
    assert row.get_attribute("aria-checked") == str(want).lower()
    page.evaluate("() => DSHostMenu.close(true)")   # Escape in a group only goes back one level
    page.wait_for_selector("#hostMenu.hidden", state="attached")


def test_the_icon_shows_the_follow_state_and_a_click_switches_it(host):
    agree(host, True)
    send(host, payload([NAMES[1], NAMES[2]], {"t0": 1.0, "t1": 2.0}, [NAMES[3]]))
    assert state(host)["sel"] == NAMES[1] and band(host)["shown"] is True
    host.click(ICON)
    agree(host, False)
    st = state(host)
    assert st["marked"] == [] and st["hidden"] == [] and band(host)["shown"] is False, "off: the marks, the band and the hidden rows go"
    host.click(ICON)
    agree(host, True)
    assert state(host)["hidden"] == [NAMES[3]] and band(host)["shown"] is True, "on: the page takes the last selection of the host"


def test_the_menu_row_and_the_icon_agree(host):
    open_menu(host)
    group(host, "View")
    host.locator('#hostMenu [data-host="host_follow_selection"]').click()
    host.wait_for_selector("#hostMenu.hidden", state="attached")
    agree(host, False)
    host.click(ICON)
    agree(host, True)
    host.evaluate("() => DSHostSel.setFollow(false)")   # a switch from elsewhere (the saved choice, a script) moves the icon too
    agree(host, False)


def test_the_saved_choice_shows_in_the_icon_after_a_reload(host):
    host.click(ICON)
    host.reload()
    host.wait_for_function("() => DSHostSel.ready")
    assert host.evaluate("() => [DSHostSel.follows(), document.querySelector('#hostFollowSelBtn').getAttribute('aria-pressed')]") == [False, "false"]


def test_the_standalone_page_has_no_such_icon(app, make_project):
    open_project(app, make_project(tracks=FOUR, seconds=6.0))
    assert app.evaluate("() => document.querySelectorAll('#hostFollowSelBtn').length") == 0
    app.evaluate("() => { DSHostSel.init(); DSHostSel.setFollow(false); }")
    assert app.evaluate("() => document.querySelectorAll('#hostFollowSelBtn').length") == 0
