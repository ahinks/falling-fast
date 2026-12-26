"""The finished items of a long job: what the model is shown, and "go on"."""

import pytest
from datetime import date


from fallingfast.brain.grammar import planner_grammar
from fallingfast.brain.prompt import the_day
from fallingfast.brain.items import HINT, MAX_ITEMS, Items, Unsaid, go_on
from fallingfast.commands import Rejected, parse_line
from test_long_jobs import at_the_desk, order


def line(text):
    return parse_line(text, width=100, height=100)


@pytest.mark.parametrize(
    ("said", "name", "done", "result"),
    [
        ('item "Order 12" done', "Order 12", True, ""),
        ('item "Order 12" done "AB12"', "Order 12", True, "AB12"),
        ('item "Order 13" failed "sold out"', "Order 13", False, "sold out"),
        ('item "A \\"B\\"" Done', 'A "B"', True, ""),
    ],
)
def test_the_line(said, name, done, result):
    cmd = line(said)
    assert cmd.args == {"name": name, "done": done, "result": result}


@pytest.mark.parametrize("said", ['item "Order 1"', 'item "" done', 'item "x" maybe', f'item "{"x" * 81}" done'])
def test_a_slip_is_told_to_the_model(said):
    assert isinstance(line(said), Rejected)


def test_prose_is_not_a_line():
    assert line("Item 3 is done, on to the next") is None


def test_numbers_in_a_row_are_one_and_a_long_list_keeps_the_newest():
    items = Items()
    for i in range(1, 41):
        items.add(f"Order {i}", True, "")
    items.add("Order 41", False, "sold out")
    items.add("Lamp", True, "")
    assert items.for_model() == ("Finished items (41), never do these again: Order 1 to 40, Lamp. Failed (1): Order 41")
    for i in range(1500):
        items.add(f"{i * 7} street", True, "")
    assert len(items.for_model()) < 2000 and "more before these" in items.for_model()
    assert items.for_model().endswith("Order 41") and f"{1499 * 7} street" in items.for_model()


def test_a_second_done_is_questioned_and_a_failed_one_may_be_done_later():
    items = Items()
    assert not items.add("A", False, "busy") and not items.add("A", True, "ok") and items.failed == []
    assert "finished before" in items.add("A", True, "ok")
    for i in range(MAX_ITEMS):
        items.add(str(i), True, "")
    assert len(items.seen) == MAX_ITEMS and "full" in items.add("one more", True, "")


def test_what_the_person_and_the_other_ai_get():
    items = Items()
    items.add("Lamp", True, "£40")
    items.add("Desk", True, "")
    items.add("Rug", False, "sold out")
    assert items.told() == "2 items done, 1 failed. Last: Desk."
    assert items.results() == "Lamp: £40\nRug: failed. sold out"
    for i in range(400):
        items.add(f"Shelf {i}", True, "£10 each")
    assert len(items.results()) < 4100 and items.results().endswith("(more left out)")


@pytest.mark.parametrize(
    "said", ["go on", "Go on.", "keep going", "please continue", "continue the job", "mach weiter"]
)
def test_words_that_take_a_job_up_again(said):
    assert go_on(said)


@pytest.mark.parametrize("said", ["go on to the next page", "continue shopping", "weiter unten", "keep going until 5"])
def test_other_words_do_not(said):
    assert not go_on(said)


@pytest.mark.parametrize("on", [True, False])
def test_the_grammar_has_it_only_when_the_prompt_does(on):
    assert ("item-name" in planner_grammar(width=100, height=100, browser=True, items=on)) is on


# -------------------------------------------------------------- whole sessions


def told(planner, n):
    return planner.calls[n]["messages"][1].content


def test_a_short_task_hears_nothing_about_it(tmp_path, monkeypatch):
    async def play(desk, planner):
        await desk.ask("book both")
        assert not any(HINT in told(planner, i) for i in range(len(planner.calls)))

    at_the_desk(tmp_path, monkeypatch, play, order("Ana"), order("Ben"), 'done "ok"')


def test_a_long_one_keeps_the_list_and_gives_it_back(tmp_path, monkeypatch):
    turns = [order(f"Guest {i}x") + f'\nitem "Order {i}" done "R{i}"' for i in range(1, 13)]

    async def play(desk, planner):
        done = await desk.ask("book them all")
        assert done["state"] == "done" and len(desk.booked) == 12
        assert HINT in told(planner, 5) and "never do these again: Order 1 to 12" in told(planner, 12)
        note = desk.session.tasks.notes(desk.session.runs and next(iter(desk.session.user_tasks)))[-1]
        assert "All booked" in note and "12 items done" in note and "Order 7: R7" in note
        assert not any(sent.startswith("item") for sent in desk.lines), "never sent to the browser"

    at_the_desk(tmp_path, monkeypatch, play, *turns, 'done "All booked"')


def test_go_on_takes_the_job_up_where_it_stopped(tmp_path, monkeypatch):
    async def play(desk, planner):
        desk.session.cfg.max_turns = 2
        await desk.ask("book the four orders")
        said = " ".join(str(e["data"]) for e in desk.events if e["type"] == "error")
        assert "2 items done. Last: Order 2." in said and 'Say "go on"' in said
        await desk.ask("go on")
        assert desk.booked == ["Guest 1x", "Guest 2x", "Guest 3x", "Guest 4x"]
        assert "book the four orders" in told(planner, 2) and "Order 1 to 2" in told(planner, 2)
        assert "Go on with what is left" in told(planner, 2)
        desk.session.cfg.max_turns = 5
        await desk.ask("go on")
        assert "Order 1 to 4" in told(planner, 4) and desk.session.unfinished is None
        await desk.ask("go on")
        assert "Order 1" not in told(planner, 5), "a finished job is not taken up again"

    turns = [order(f"Guest {i}x") + f'\nitem "Order {i}" done' for i in range(1, 5)]
    at_the_desk(tmp_path, monkeypatch, play, *turns, 'done "4 booked"', 'done "Nothing to do"')


SITE = "https://desk2.example"


def walk(pages, u=None):
    """[(page, how many lines were written by then)] -> what it was asked for on each page."""
    u, asked = u or Unsaid(), []
    for name, count in pages:
        u.at(f"{SITE}/{name}", name, count)
        asked.append(u.left)
    return asked


def test_an_item_left_without_a_line_is_asked_for():
    straight = [("", 0), ("order/1", 0), ("order/2", 0), ("order/2", 0), ("order/3", 1), ("order/4", 1)]
    assert walk(straight) == ["", "", "order/1", "order/1", "", "order/3"]
    by_the_list = [("", 0), ("order/1", 0), ("", 0), ("order/2", 0), ("", 0), ("order/3", 1), ("", 1), ("order/4", 2)]
    assert walk(by_the_list) == ["", "", "", "", "order/2", "", "order/3", ""]


def test_it_is_not_asked_for_forever_and_not_for_other_pages():
    assert walk([(name, 0) for name in ("", "help", "about", "", "order/1", "", "help")]) == [""] * 7
    u = Unsaid()
    assert sum(map(bool, walk([(f"page/{k}", 0) for k in range(20)], u))) == Unsaid.TIMES
    assert "item line" not in u.for_model()


def test_the_model_is_told_what_day_it_is(tmp_path, monkeypatch):
    async def play(desk, planner):
        await desk.ask("Book a table for 1 May")
        told = str(planner.calls[0]["messages"][0].content)
        assert the_day(date.today()) in told

    at_the_desk(tmp_path, monkeypatch, play, 'done "ok"')


@pytest.mark.parametrize(
    ("today", "to_come", "over"),
    [
        (date(2026, 12, 26), "2027-05-01", "2026-05-01"),
        (date(2027, 3, 1), "2027-05-01", "2026-05-01"),
        (date(2028, 2, 29), "2028-05-01", "2027-05-01"),
    ],
)
def test_a_day_without_a_year(today, to_come, over):
    said = the_day(today)
    assert f"Today is {today:%A}, {today.isoformat()}." in said
    assert f'"1 May" is then {to_come}' in said and said.endswith(f"the last one: {over}.")
