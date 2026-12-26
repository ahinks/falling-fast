"""A long job: one yes for its Book button, limits that count from the last
progress, and a question nobody answered. A synthetic site, no model service."""

import asyncio
import json

import pytest

from fallingfast.commands import Command
from fallingfast.config import Config, ConfigError, load_config
from fallingfast.safety import one_yes
from fallingfast.server import dispatch
from test_learned import SHOP, Shop, el, in_shop

NAME = el(1, "AXTextField", "Name", single_line=True)


class Desk(Shop):
    """Every Book clears the form and adds a line; `button` is what it is called."""

    button = "Book"
    host = SHOP
    more = {}

    def __init__(self, folder):
        super().__init__(folder)
        self.booked, self.url = [], self.host + "/desk"

    def controls(self):
        return [dict(NAME, value=self.query), el(2, "AXButton", self.button, **self.more), el(3, "AXButton", "Next")], (
            f"{len(self.booked)} booked"
        )

    async def send(self, message):
        was = len(self.lines)
        await super().send(message)
        for line in self.lines[was:]:
            if line.startswith("press #2"):
                self.booked.append(self.query)
                self.look()

    def asked(self):
        return [e["data"]["summary"] for e in self.events if e["type"] == "confirm.request"]


def at_the_desk(tmp_path, monkeypatch, play, *turns, desk=Desk):
    monkeypatch.setattr("test_learned.Shop", desk)
    in_shop(tmp_path, monkeypatch, play, list(turns))


def order(name):
    return f'type #1 "{name}"\npress #2'


# ------------------------------------------------------------------ one yes


def test_one_yes_covers_the_book_button_until_the_task_ends(tmp_path, monkeypatch):
    async def play(desk, planner):
        done = await desk.ask("book the three orders")
        assert done["state"] == "done" and desk.booked == ["Ana", "Ben", "Cleo"]
        assert len(desk.asked()) == 1 and one_yes.NOTE in desk.asked()[0]
        await desk.ask("book one more")
        assert desk.booked[-1] == "Dora" and len(desk.asked()) == 2, "the next task asks again"

    at_the_desk(
        tmp_path, monkeypatch, play,
        order("Ana"), order("Ben"), order("Cleo"), 'done "3 booked"', order("Dora"), 'done "booked"',
    )  # fmt: skip


def test_the_same_booking_twice_asks_again(tmp_path, monkeypatch):
    async def play(desk, planner):
        await desk.ask("book the orders")
        assert desk.booked == ["Ana", "Ben", "Ana"] and len(desk.asked()) == 2

    at_the_desk(tmp_path, monkeypatch, play, order("Ana"), order("Ben"), order("Ana"), 'done "booked"')


@pytest.mark.parametrize("name", ["Send", "Pay now", "Delete", "Book for £120", "Place order", "Cancel booking"])
def test_every_other_risky_button_asks_each_time(name, tmp_path, monkeypatch):
    class Other(Desk):
        button = name

    async def play(desk, planner):
        await desk.ask("do the orders")
        assert len(desk.asked()) == 2 and not any(one_yes.NOTE in a for a in desk.asked())

    at_the_desk(tmp_path, monkeypatch, play, order("Ana"), order("Ben"), 'done "ok"', desk=Other)


def test_the_yes_is_for_one_site(tmp_path, monkeypatch):
    async def play(desk, planner):
        await desk.ask("book both")
        assert len(desk.booked) == 2 and len(desk.asked()) == 2

    away = 'open "https://other.example/desk"'
    at_the_desk(tmp_path, monkeypatch, play, order("Ana"), away, order("Ben"), 'done "booked"')


def test_no_is_not_remembered_as_yes(tmp_path, monkeypatch):
    async def play(desk, planner):
        desk.approve = False
        done = await desk.ask("book both")
        assert done["state"] == "stopped" and desk.booked == []
        assert any("you said no to a step" in str(e["data"]) for e in desk.events if e["type"] == "error")
        desk.approve = True
        await desk.ask("book both")
        assert len(desk.asked()) == 2

    at_the_desk(tmp_path, monkeypatch, play, order("Ana"), order("Ana"), 'done "booked"')


@pytest.mark.parametrize(
    ("element", "is_it"),
    [
        (el(2, "AXButton", "Book"), True),
        (el(2, "button", "Reserve"), True),
        (el(2, "AXLink", "Book"), False),
        (el(2, "AXButton", "Book", dialog="Total: 40"), False),
        (el(2, "AXButton", "Book and pay"), False),
        (el(2, "AXButton", "Book", id="payButton"), False),
        (el(2, "AXButton", "Book review"), False),
        (el(2, "AXButton", ""), False),
    ],
)
def test_what_counts_as_a_book_button(element, is_it):
    cmd = Command("el_press", {"element": element}, "press #2")
    assert bool(one_yes.books_only(cmd)) is is_it


# ------------------------------------------------- a question nobody answers


class Away(Desk):
    """The person is somewhere else."""

    async def send(self, message):
        if '"confirm.request"' in message:
            self.events.append(json.loads(message))
            return
        await super().send(message)


def test_a_missed_question_waits_long_and_then_says_why_it_stopped(tmp_path, monkeypatch):
    monkeypatch.setattr(dispatch, "ANSWER_LATER_S", 0.3)

    async def play(desk, planner):
        done = await desk.ask("book it")
        ask = next(e["data"] for e in desk.events if e["type"] == "confirm.request")
        assert ask["waits"] is True and ask["countdown_s"] == 0.3
        assert desk.booked == [] and done["state"] == "stopped"
        closed = [e["data"]["confirm_id"] for e in desk.events if e["type"] == "confirm.closed"]
        assert closed == [ask["confirm_id"]]
        said = " ".join(str(e["data"]) for e in desk.events if e["type"] == "error")
        assert "got no answer" in said and "was not done" in said

    at_the_desk(tmp_path, monkeypatch, play, order("Ana"), desk=Away)


def test_the_time_to_answer_is_not_the_tasks(tmp_path, monkeypatch):
    class Slow(Away):
        async def send(self, message):
            await super().send(message)
            if '"confirm.request"' in message:
                key = self.events[-1]["data"]["confirm_id"]
                asyncio.get_running_loop().call_later(1.5, self.session.resolve, key, True)

    async def play(desk, planner):
        desk.session.cfg.max_seconds = 1.0
        done = await desk.ask("book it")
        assert done["state"] == "done" and desk.booked == ["Ana"]

    at_the_desk(tmp_path, monkeypatch, play, order("Ana"), 'done "booked"', desk=Slow)


# -------------------------------------------------------------------- limits


def test_a_job_that_gets_somewhere_goes_past_ten_turns(tmp_path, monkeypatch):
    names = [f"Guest {chr(65 + i)}" for i in range(24)]

    async def play(desk, planner):
        done = await desk.ask("book them all")
        assert done["state"] == "done" and desk.booked == names and len(desk.asked()) == 1

    at_the_desk(tmp_path, monkeypatch, play, *map(order, names), 'done "24 booked"')


def test_going_round_in_circles_ends_as_early_as_before(tmp_path, monkeypatch):
    async def play(desk, planner):
        done = await desk.ask("tidy up")
        assert done["state"] == "stopped" and 10 <= len(planner.calls) <= 13
        said = " ".join(str(e["data"]) for e in desk.events if e["type"] == "error")
        assert "not getting any further" in said

    at_the_desk(tmp_path, monkeypatch, play, *['type #1 "A"', 'type #1 "B"'] * 30)


@pytest.mark.parametrize("own", [dict(max_turns=5), dict(long_job_minutes=0)])
def test_the_users_own_limit_is_final(own, tmp_path, monkeypatch):
    async def play(desk, planner):
        for key, value in own.items():
            setattr(desk.session.cfg, key, value)
        await desk.ask("book them all")
        assert len(desk.booked) == own.get("max_turns", 10)
        said = " ".join(str(e["data"]) for e in desk.events if e["type"] == "error")
        assert ("the limit in your own settings" in said) is ("max_turns" in own) and "30 minutes" not in said

    at_the_desk(tmp_path, monkeypatch, play, *[order(f"Guest {i}x") for i in range(20)])


def test_the_longest_a_job_may_take_ends_it(tmp_path, monkeypatch):
    async def play(desk, planner):
        desk.session.cfg.long_job_minutes = 0.6  # 15 turns
        await desk.ask("book them all")
        assert len(desk.booked) == 15
        said = " ".join(str(e["data"]) for e in desk.events if e["type"] == "error")
        assert "the longest a job may take" in said

    at_the_desk(tmp_path, monkeypatch, play, *[order(f"Guest {i}x") for i in range(20)])


def test_limits_per_mode_and_what_the_setting_takes(monkeypatch):
    cfg = Config()
    assert (cfg.job_turns_for("browser"), cfg.job_seconds_for("browser")) == (750, 1800)
    for mode in ("dry-run", "guide"):
        assert (cfg.job_turns_for(mode), cfg.job_seconds_for(mode)) == (6, 120)
    assert Config(max_turns=4).job_turns_for("browser") == 4
    assert Config(max_seconds=60).job_seconds_for("browser") == 60
    monkeypatch.setenv("FALLINGFAST_LONG_JOB_MINUTES", "90")
    assert load_config().long_job_minutes == 90
    for bad in ("-1", "nan", "2000"):
        monkeypatch.setenv("FALLINGFAST_LONG_JOB_MINUTES", bad)
        with pytest.raises(ConfigError):
            load_config()
