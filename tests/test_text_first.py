"""App sessions without a screenshot on turns where the list of controls says enough."""

import re
from io import BytesIO
from pathlib import Path

import pytest
from PIL import Image

from fallingfast.brain.prompt import system_prompt
from fallingfast.config import Config, ConfigError, load_config
from fallingfast.elements import ACTIONABLE, ElementTable
from fallingfast.live.resolve import INTERACTIVE, TEXT_ROLES

from test_pointer import ScriptedPointer
from test_until import DISPLAY, H, W, Rig, jpeg

NAMES = ["Open", "Save", "Print", "Find", "Close"]


def images(rig):
    return [call["images"] for call in rig.provider.calls]


def rig(*turns, names=NAMES, **cfg):
    r = Rig(*turns, **{"text_first": True, **cfg})
    r.table(names)
    return r


def test_a_full_list_of_named_controls_goes_without_the_screenshot():
    r = rig('note "seen"\n')
    r.run()
    assert images(r)[0] == 0
    assert "No screenshot this turn (app view 640x400 px). To see it: inspect 0 0 640 400" in r.context(0)
    assert '#1 button "Open"\n' in r.context(0)  # its place is not needed: #1 presses it


def test_off_every_turn_has_the_screenshot():
    r = rig('note "seen"\n', text_first=False)
    r.run()
    assert images(r) == [1, 1] and '#1 button "Open" @' in r.context(0)


def test_the_planner_can_ask_to_see():
    r = rig(f"inspect 0 0 {W} {H}\n", 'note "seen"\n')
    r.run()
    assert images(r) == [0, 1, 0]


def test_a_part_comes_with_the_whole_view():
    r = rig("inspect 10 10 100 100\n")
    r.run()
    assert images(r) == [0, 2]


def test_after_something_did_nothing_it_sees_why():
    r = rig("click 50 40\n", 'note "seen"\n')
    r.run()
    assert images(r)[:2] == [0, 1] and "No visible screen change" in r.context(1)


@pytest.mark.parametrize(
    "rows, truncated, enough",
    [
        ([("AXButton", n) for n in NAMES], False, True),
        ([("AXButton", n) for n in NAMES], True, False),  # there is more than the list says
        ([("AXButton", n) for n in NAMES[:4]], False, False),  # a canvas with a toolbar
        ([("AXButton", n) for n in NAMES] + [("AXButton", "")] * 2, False, False),  # icons without names
        ([("button", n) for n in NAMES], False, True),  # as Windows and Linux name them
        ([("field", "Name"), ("checkbox", "Remind me"), *[("button", n) for n in NAMES[:3]]], False, True),
        ([("text", n) for n in NAMES], False, False),
        ([("AXStaticText", n) for n in NAMES], False, False),  # words, nothing to press
        ([], False, False),
    ],
)
def test_when_the_list_says_enough(rows, truncated, enough):
    els = {i: {"role": role, "title": name, "x": 0, "y": 0, "w": 9, "h": 9} for i, (role, name) in enumerate(rows, 1)}
    assert ElementTable("t", 1, W, H, els, truncated=truncated).says_enough() is enough


def test_every_control_the_clients_list_is_known_here():
    # Once only the names a Mac uses were: on Windows and Linux the screenshot always went along.
    source = (Path(__file__).parents[1] / "clients/core/src/privacy.rs").read_text(encoding="utf-8")
    names = set(re.findall(r'"(\w+)"', re.search(r"const CONTROLS: .*?\];", source, re.S).group(0)))
    assert len(names) == 13
    assert names - {"document", "terminal"} <= ACTIONABLE  # those two hold text, they are not pressed
    assert {"field", "combobox"} <= TEXT_ROLES <= INTERACTIVE


def test_an_empty_desktop_is_not_sent_as_a_picture():
    from fallingfast.types import Frame

    def desk(picture, **cfg):
        r = Rig('note "seen"\n', own_desktop=True, **cfg)
        r.elements.latest = None
        r.ring.push(Frame(picture, W, H, r.clock.now(), display=DISPLAY), seq=9)
        r.run()
        return r

    buf = BytesIO()
    Image.new("RGB", (W, H), "#202020").save(buf, "JPEG", quality=50)
    r = desk(buf.getvalue())
    assert images(r)[0] == 0 and "Your desktop is empty: open an app first." in r.context(0)
    assert images(desk(jpeg((40, 40, 90, 90))))[0] == 1  # an app that lists nothing


def test_an_app_that_just_opened_gets_a_moment_to_name_its_controls():
    r = Rig('open "Notes"\n', 'note "seen"\n', own_desktop=True, text_first=True)
    r.elements.latest = None

    def opened(rig):
        rig.show((40, 40, 90, 90))
        rig.table(NAMES)

    r.run(after=0.4, change=opened)
    assert '#1 button "Open"' in r.context(1) and images(r)[1] == 0


def test_an_app_that_has_drawn_nothing_yet_is_not_called_an_empty_desktop():
    from fallingfast.types import Frame

    buf = BytesIO()
    Image.new("RGB", (W, H), "#202020").save(buf, "JPEG", quality=50)
    r = Rig('open "Notes"\n', 'note "seen"\n', own_desktop=True, text_first=True)
    r.elements.latest = None

    def opened(rig):
        rig.ring.push(Frame(buf.getvalue(), W, H, rig.clock.now(), display=DISPLAY), seq=99)

    r.run(after=0.4, change=opened)
    assert "The app shows nothing yet: wait 1000." in r.context(1)
    assert "Your desktop is empty" not in r.context(1)


def test_after_the_pointer_clicked_only_that_place_is_shown():
    r = rig('point "Click Harbour on the map"\n', 'note "seen"\n')

    class Pin(ScriptedPointer):
        async def point(self, *args, **kw):
            result = await super().point(*args, **kw)
            r.show((560, 340, 630, 395))  # the app shows it was clicked
            r.table(NAMES)
            return result

    r.brain.pointer = Pin(["move 600 380", "click 620 390"])
    r.run()
    assert images(r) == [0, 1, 0], "no whole screenshot, and the small one once"
    assert "Image 1: around the place clicked for 'Click Harbour on the map', now." in r.context(1)


@pytest.mark.parametrize("status", ["timeout", "stopped", "impossible", "error"])
def test_what_was_written_after_a_click_that_did_not_happen_does_not_run(status):
    r = rig('point "Click Harbour on the map"\npress #2\n', 'note "seen"\n')
    r.brain.pointer = ScriptedPointer([], status=status)
    r.run()
    assert not r.backend.posted, "nothing was saved"
    assert "The 1 line(s) after the point line did not run: 'press #2'" in r.context(1)
    assert images(r)[1] == 1  # and the model looks for itself


def test_what_a_pointer_can_find_needs_no_screenshot_first():
    words = "Do not inspect first to find it"
    assert words in system_prompt(elements=True, text_first=True, pointer=True)
    assert words not in system_prompt(elements=True, pointer=True)
    assert words not in system_prompt(elements=True, text_first=True)


def test_the_prompt_stays_the_same_on_every_turn_of_a_kind():
    with_table = system_prompt(elements=True, text_first=True)
    assert "Most turns come without a screenshot" in with_table
    assert "Most turns" not in system_prompt(elements=True)


def test_the_setting(monkeypatch):
    assert Config().text_first == "auto"
    monkeypatch.setenv("FALLINGFAST_TEXT_FIRST", "sometimes")
    with pytest.raises(ConfigError, match="text_first must be"):
        load_config()
