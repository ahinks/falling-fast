"""An answer may not name codes and numbers that no page said."""

import asyncio

import pytest

from fallingfast.act.executor import ExecResult
from fallingfast.brain.grounded import unseen
from fallingfast.elements import Page
from test_until import Rig

BOOK = (
    "UPC | a897fe39b1053632 |\nPrice £1,051.70\nIn stock (22 available)\nPublished 17 Oct 2024, 43,564 KB\nTel 555-0142"
)


@pytest.mark.parametrize(
    "answer",
    [
        "UPC a897fe39b1053632, 22 in stock",
        "It costs £1051.7",
        "£1,051.70 for one",
        "Published 2024-10-17, 43564 KB",  # a date written another way
        "Call 555-0142, open until 18:30",
        "There are 14 books, 2 turns",  # small counts are often worked out
        "It was 2024",
    ],
)
def test_what_a_page_says_passes(answer):
    assert unseen(answer, [BOOK]) == []


@pytest.mark.parametrize(
    "answer, what",
    [
        ("UPC c02a58c97f7ecee6 and 19 copies", ["c02a58c97f7ecee6"]),
        ("It costs £23.21", ["23.21"]),
        ("It was 105", ["105"]),  # not because 1051.70 begins with it
        ("Order 48213 or 48213", ["48213"]),
    ],
)
def test_what_no_page_says_is_named(answer, what):
    assert unseen(answer, [BOOK]) == what


def shop(*turns, **cfg):
    rig = Rig(
        *turns, page=Page(title="A Light in the Attic", url="https://shop.test/a", text=BOOK), browser=True, **cfg
    )
    rig.provider.supports_images = False
    return rig


def test_a_made_up_code_gets_one_more_look_then_a_right_answer():
    rig = shop('say "UPC c02a58c97f7ecee6"\ndone "UPC c02a58c97f7ecee6"\n', 'done "UPC a897fe39b1053632"\n')
    result = rig.run()
    assert (result.status, result.summary, result.turns) == ("done", "UPC a897fe39b1053632", 2)
    assert "Your answer has c02a58c97f7ecee6, which no page you read says" in rig.context(1)


def test_the_same_answer_again_is_marked_for_who_asked():
    rig = shop('done "Total 4821.50"\n', 'done "Total 4821.50"\n')
    result = rig.run()
    assert (result.status, result.turns) == ("done", 2)
    assert result.summary == "Total 4821.50 (Check this: 4821.50 was on no page read.)"


def test_what_the_user_said_and_earlier_answers_are_known():
    rig = shop('done "Kept 9917 as asked"\n')
    rig.brain.transcript.append("keep 9917")
    assert rig.run().turns == 1


def test_nothing_is_checked_once_a_picture_was_shown_or_outside_the_browser():
    for rig in (Rig('done "It says 9917"\n', browser=True), Rig('done "It says 9917"\n')):
        assert rig.run().turns == 1, "what a picture said is not known here"


def test_a_control_picked_before_the_place_was_in_view_is_not_pressed():
    """`find "The Black Maria"` and `press #1` in one reply opened another book."""
    rig = Rig('find "Black Maria"\npress #1\n', 'find "Black Maria"\npress #2\n', browser=True, find=True)
    rig.table(["A Light in the Attic", "The Black Maria"], page=Page(title="Books", text="The Black Maria"))
    pressed = []

    async def execute(cmd, frame):
        if cmd.verb == "find":
            return ExecResult(cmd, found=(1, 1))
        if cmd.verb == "el_press":
            pressed.append(cmd.args["el"])
        return ExecResult(cmd)

    rig.brain.executor.execute = execute
    result = asyncio.run(rig.brain.run("open it"))
    assert result.status == "done", result.error
    assert pressed == [2]
    assert "after the place found did not run: 'press #1'" in rig.context(1)


def test_a_number_with_its_unit_against_it_is_read():
    assert unseen("1,686 ft (514 m)", ["Elevation 1,686ft (514m)"]) == []
    assert unseen("514 m", ["code 514abcdef"]) == ["514"]


def test_a_second_try_at_a_sign_in_is_told_whose_field_it_is():
    """A small model pressed Log in four times next to an empty password field."""
    rig = Rig(
        "press return\n",
        'say "Please fill in your password."\n',
        page=Page(url="https://shop.test/in", text="Sign in\n(only the user may fill this field; ...)"),
        browser=True,
    )
    rig.provider.supports_images = False
    rig.run()
    assert "field only the user may fill (a password" not in rig.context(0)
    assert "ask the user to fill it with say" in rig.context(1)


def in_an_app(*turns, pictures=False):
    rig = Rig(*turns)
    rig.provider.supports_images = pictures
    rig.table(["1: A Month | B Sales", "2: A August | B 648"])
    return rig


def test_a_number_no_app_listed_gets_one_more_look_from_a_model_without_pictures():
    """It never got the file open, and said January had the most, with 45,000."""
    rig = in_an_app('done "January, 45,000"\n', 'done "August, 648"\n')
    result = rig.run()
    assert (result.status, result.summary, result.turns) == ("done", "August, 648", 2)
    assert "Your answer has 45000, which nothing the app listed says" in rig.context(1)

    result = in_an_app('done "January, 45,000"\n', 'done "January, 45,000"\n').run()
    assert result.summary.endswith("(Check this: 45000 was in nothing the app listed.)")
    assert in_an_app('done "August, 648"\n').run().turns == 1
    assert in_an_app('done "January, 45,000"\n', pictures=True).run().turns == 1, "a picture may have said it"
