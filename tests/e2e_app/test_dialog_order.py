"""#691: one button order in every dialog of the page: Cancel on the left, the primary choice on the right, and a
destructive primary is red. askConfirm makes the order from the roles of the buttons, whatever order a caller lists.
Checked in the browser with a list in the worst order, and with real dialogs the page opens itself (Remove Track,
unsaved changes on quit, Re-analyze of all tracks). The dialog is opened by the page's own function; nothing
is sent to the system."""
from playwright.sync_api import expect

from app_support import open_project
from test_menus import with_hits

DIALOG = "#confirmModal"
BUTTONS = f"{DIALOG} button"
RED = "rgb(229, 83, 75)"

# the last button of each dialog is the primary one, the first is Cancel (when it has one)
READ = """() => [...document.querySelectorAll('#confirmActions button')].map(b => (
  { act: b.dataset.act, primary: b.classList.contains('primary'), bg: getComputedStyle(b).backgroundColor }))"""


def read(app):
    expect(app.locator(DIALOG)).to_be_visible()
    return app.evaluate(READ)


def assert_order(btns, cancel=True):
    assert btns, "the dialog has no buttons"
    assert btns[-1]["primary"], btns
    assert [b["act"] for b in btns].count("cancel") == (1 if cancel else 0), btns
    if cancel:
        assert btns[0]["act"] == "cancel", btns
    assert sum(b["primary"] for b in btns) == 1, btns


def test_a_list_in_the_worst_order_is_shown_cancel_first_and_primary_last(app, make_project):
    open_project(app, make_project())
    app.evaluate("""() => { window.__ans = null; askConfirm({ title: "Order", msg: "m", buttons: [
      { act: "go", label: "Go", cls: "primary" }, { act: "other", label: "Other" }, { act: "cancel", label: "Cancel" }] }).then(a => { window.__ans = a; }); }""")
    btns = read(app)
    assert [b["act"] for b in btns] == ["cancel", "other", "go"]
    assert_order(btns)
    app.click(f"{BUTTONS} >> nth=-1")
    assert app.evaluate("() => window.__ans") == "go"


def test_a_destructive_primary_is_red_and_a_plain_primary_is_not(app, make_project):
    open_project(app, make_project())
    for act, red in (("delete", True), ("remove", True), ("discard", True), ("save", False), ("go", False)):
        app.evaluate("""(act) => { askConfirm({ title: "Red?", msg: "m", buttons: [
          { act, label: "Do it", cls: "primary" }, { act: "cancel", label: "Cancel" }] }); }""", act)
        btns = read(app)
        assert (btns[-1]["bg"] == RED) is red, (act, btns)
        assert btns[0]["bg"] != RED, btns   # Cancel is never red
        app.click(f"{BUTTONS} >> nth=0")
        expect(app.locator(DIALOG)).to_be_hidden()


def test_real_dialogs_have_cancel_first_and_the_primary_last(app, make_project):
    folder = make_project(tracks=(("A", "kick", 36), ("B", "snare", 38)))
    sid = open_project(app, folder)
    with_hits(app, sid, {"A": [0.5, 1.0], "B": [0.6, 1.1]})
    # Track > Remove Track
    app.evaluate("() => { removeTrack('B'); }")
    btns = read(app)
    assert_order(btns)
    assert btns[-1]["act"] == "remove" and btns[-1]["bg"] == RED, btns
    app.click(f"{BUTTONS} >> nth=0")
    expect(app.locator(DIALOG)).to_be_hidden()
    # unsaved changes
    app.evaluate("() => { S.dirty = true; guardDirty('quit'); }")
    btns = read(app)
    assert_order(btns)
    assert [b["act"] for b in btns] == ["cancel", "skip", "save"], btns
    app.click(f"{BUTTONS} >> nth=0")
    expect(app.locator(DIALOG)).to_be_hidden()
    app.evaluate("() => { S.dirty = false; }")
    # Re-analyze of all tracks that have hits
    app.evaluate("() => { startAnalysis(S.order.slice()); }")
    btns = read(app)
    assert_order(btns)
    assert btns[-1]["act"] == "go", btns
    app.click(f"{BUTTONS} >> nth=0")
    expect(app.locator(DIALOG)).to_be_hidden()
