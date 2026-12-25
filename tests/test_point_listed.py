"""Pointer steps that the app's own list of controls answers (point/listed.py)."""

import asyncio

import pytest

from fallingfast.elements import ElementStore, ElementTable
from fallingfast.point.dexter import PointResult
from fallingfast.point.listed import beside, line_for
from brain_host import as_brain_host
from test_pointer import H, W, ScriptedPointer, brain_with


@pytest.fixture(autouse=True)
def _mac_brain(monkeypatch):
    as_brain_host(monkeypatch, "macos")  # brain_with's gate names macOS


def el(role, title, x=100, y=100, w=60, h=20, **more):
    return {"role": role, "title": title, "x": x, "y": y, "w": w, "h": h, "enabled": True, **more}


def table(*elements, **more):
    return ElementTable("t1", 1, W, H, dict(enumerate(elements, 1)), **more)


APP = table(
    el("AXButton", "Apply"),
    el("AXCheckBox", "Play sounds", 140, 60, 13, 13),
    el("AXStaticText", "Apply"),
    el("AXButton", "Delete"),
    el("AXButton", "Delete", 200),
    el("AXTextField", "Name"),
    el("AXRow", "Privacy"),
    el("AXButton", "Later", enabled=False),
    el("AXButton", "Open"),
    el("AXLink", "Open"),
)


@pytest.mark.parametrize(
    "step, line",
    [
        ('Click the "Apply" button', "press #1"),
        ("click Apply.", "press #1"),
        ('Click the checkbox for "Play sounds"', "press #2"),
        ('Press the button called "apply"', "press #1"),
        ('Click the "Name" field', "focus #6"),
        ('Click "Privacy" in the list on the left', "press #7"),
        ('Click "Open"', None),  # a button and a link
        ('Click the "Open" link', "press #10"),
        ('Double click "Privacy"', "double click 130 110"),
        ('Right-click the "Privacy" row', "right click 130 110"),
        ('Click the "Delete" button', None),  # two of them
        ('Click the "Later" button', None),  # off: the pointer may see why
        ('Click the "Apply" checkbox', None),
        ('Click the arrow beside "Apply"', None),
        ('Click the "Apply" arrow', None),
        ('Drag "Apply" to "Privacy"', None),
        ("Click the save icon", None),
    ],
)
def test_a_step_that_only_names_a_listed_control_needs_no_pointer(step, line):
    assert line_for(step, APP) == line


def test_a_cut_or_missing_list_answers_nothing():
    assert line_for('Click "Apply"', None) is None
    assert line_for('Click "Apply"', table(el("AXButton", "Apply"), truncated=True)) is None


def test_a_click_just_beside_the_only_checkbox_there_means_it():
    step = 'Click the checkbox next to "Ana"'
    assert beside(step, 143, 76, APP) == (146, 66)
    assert beside(step, 146, 66, APP) is None, "already on it"
    assert beside(step, 143, 90, APP) is None, "too far"
    assert beside("Click the row of Ana", 143, 76, APP) is None
    two = table(el("AXCheckBox", "a", 140, 60, 13, 13), el("AXCheckBox", "b", 140, 78, 13, 13))
    assert beside(step, 143, 75, two) is None, "either one"


def brain_seeing(pointer, script, elements):
    brain, backend, provider = brain_with(pointer, script)
    brain.elements = ElementStore()
    brain.elements.put(elements)
    return brain, backend, provider


def test_the_brain_skips_the_pointer_and_still_passes_the_gate():
    pointer = ScriptedPointer(["click 1 1"])
    apply = table(el("AXButton", "Apply"))
    brain, _, _ = brain_seeing(pointer, 'point "Click the \\"Apply\\" button"\ndone "ok"\n', apply)
    result = asyncio.run(brain.run("apply"))
    assert pointer.calls == []
    step = next(t for t in result.timings if t.command.startswith("press #1"))
    assert step.extra["verdict"] in ("allow", "confirm")


def test_a_toggle_of_the_same_name_and_one_behind_the_dialog_are_not_it():
    """Both were pressed on screens the rules had not seen before."""
    twice = table(el("AXButton", "Shuffle"), el("AXCheckBox", "Shuffle", 100, 700))
    assert line_for("Click the Shuffle button", twice) is None
    assert line_for("Click the Mute button", table(el("AXCheckBox", "Mute"))) == "press #1"
    behind = el("AXTextField", "Search")
    assert line_for("Click the Search field in the dialog", table(behind)) is None
    assert line_for("Click the Search field in the dialog", table({**behind, "dialog": "Print"})) == "focus #1"


def test_the_brain_moves_a_near_miss_onto_the_checkbox():
    pointer = ScriptedPointer(["click 143 76"])
    boxes = table(el("AXCheckBox", "", 140, 60, 13, 13), el("AXRow", "Ana", 100, 50, 300, 40))
    brain, _, _ = brain_seeing(pointer, 'point "Click the checkbox next to Ana"\ndone "ok"\n', boxes)
    result = asyncio.run(brain.run("tick"))
    assert any(t.command.startswith("click 146 66") for t in result.timings)


def test_a_pointer_that_ran_out_of_time_is_not_waited_for_again():
    class Slow(ScriptedPointer):
        async def point(self, instruction, **kw):
            self.calls.append(instruction)
            return PointResult("timeout", "no done after 20 s")

    pointer = Slow([])
    brain, _, provider = brain_with(pointer, ['point "Click the bin"\n', 'point "Click the pen"\n', 'done "ok"\n'])
    brain.cfg.max_turns = 3
    asyncio.run(brain.run("t"))
    assert pointer.calls == ["Click the bin"]
    assert "too slow on this computer" in provider.calls[2]["messages"][1].content
