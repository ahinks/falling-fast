"""App sessions without a screenshot on turns where the list of controls says enough."""

import pytest

from fallingfast.brain.prompt import system_prompt
from fallingfast.config import Config, ConfigError, load_config
from fallingfast.elements import ElementTable

from test_until import H, W, Rig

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
        ([("AXStaticText", n) for n in NAMES], False, False),  # words, nothing to press
        ([], False, False),
    ],
)
def test_when_the_list_says_enough(rows, truncated, enough):
    els = {i: {"role": role, "title": name, "x": 0, "y": 0, "w": 9, "h": 9} for i, (role, name) in enumerate(rows, 1)}
    assert ElementTable("t", 1, W, H, els, truncated=truncated).says_enough() is enough


def test_the_prompt_stays_the_same_on_every_turn_of_a_kind():
    with_table = system_prompt(elements=True, text_first=True)
    assert "Most turns come without a screenshot" in with_table
    assert "Most turns" not in system_prompt(elements=True)


def test_the_setting(monkeypatch):
    assert Config().text_first == "auto"
    monkeypatch.setenv("FALLINGFAST_TEXT_FIRST", "sometimes")
    with pytest.raises(ConfigError, match="text_first must be"):
        load_config()
