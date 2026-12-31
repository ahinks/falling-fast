"""A form that a site hands back empty: the model is told so, once. No model service."""

import pytest

from fallingfast.brain.emptied import HINT, Emptied
from fallingfast.commands import parse_line
from test_learned import SHOP, el
from test_long_jobs import Desk, at_the_desk
from test_repeat import screen

URL = SHOP + "/desk"
FILL = ('type #1 "Ana"', 'type #2 "5"')


def form(name="", amount="", *, url=URL, **more):
    controls = [
        el(1, "AXTextField", "Name", value=name, **more),
        el(2, "AXTextField", "Quantity", value=amount),
        el(3, "AXButton", "Book"),
    ]
    return screen(url, "Order", "Sold out. Choose another colour.", controls)


def after(*lines, on=None):
    page, seen = on or form(), Emptied()
    for line in lines:
        seen.ran(parse_line(line, width=1280, height=800, elements=page), page.page.url)
    return seen


def test_it_says_so_once():
    seen = after(*FILL, "press #3")
    assert seen.look(form()) == HINT and seen.look(form()) == ""


def test_also_when_the_press_came_a_turn_later():
    seen = after(*FILL)
    assert seen.look(form("Ana", "5")) == ""
    seen.ran(parse_line("press #3", width=1280, height=800, elements=form("Ana", "5")), URL)
    assert seen.look(form()) == HINT


@pytest.mark.parametrize(
    "lines, page",
    [
        (FILL, form()),  # not sent yet
        ((*FILL, "press #3"), form("Ana", "5")),  # kept what was typed
        ((*FILL, "press #3"), form("", "5")),  # only one of them is gone
        ((*FILL, "press #3"), form(url=SHOP + "/thanks")),  # another page
        (('type #1 "Ana"', "press #3"), form()),  # one box: a search or a chat
        ((*FILL, "press #3"), None),
    ],
)
def test_it_keeps_quiet(lines, page):
    assert after(*lines).look(page) == ""


class Clears(Desk):
    """Two fields; Book empties both."""

    def controls(self):
        self.held = getattr(self, "held", {})
        return [
            el(1, "AXTextField", "Name", value=self.held.get(1, "")),
            el(2, "AXTextField", "Quantity", value=self.held.get(2, "")),
            el(3, "AXButton", "Book"),
        ], f"{len(self.booked)} sent"

    async def send(self, message):
        was = len(self.lines)
        await super().send(message)
        for line in self.lines[was:]:
            if line.startswith("type #"):
                self.held[int(line[6])] = line.split('"')[1]
            elif line.startswith("press #3"):
                self.held = {}
                self.booked.append(line)
            self.look()


def test_the_model_reads_it(tmp_path, monkeypatch):
    async def play(desk, planner):
        await desk.ask("book it")
        pages = [str(call["messages"][1].content) for call in planner.calls]
        assert [HINT in p for p in pages] == [False, True, False]

    turns = "\n".join((*FILL, "press #3")), 'type #2 "6"', 'done "booked"'
    at_the_desk(tmp_path, monkeypatch, play, *turns, desk=Clears)
