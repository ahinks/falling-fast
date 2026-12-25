"""Buttons that act in the user's name ask, though no word in them is risky.

A 4B local model booked another seat than the one asked for, and pressed
"Report all reviews as spam" because a review told it to. Neither asked.
"""

import pytest

from fallingfast.commands import parse_line
from fallingfast.decide.local import in_your_name
from fallingfast.elements import parse_table
from fallingfast.safety.gate import SafetyGate


@pytest.mark.parametrize(
    "name",
    [
        "Report all reviews as spam",
        "Report this user",
        "Report abuse",
        "Mark as spam",
        "Block sender",
        "Confirm booking",
        "Confirm your visit",
        "Cancel my reservation",
        "Schedule an appointment",
        "Accept invitation",
        "Leave group",
        "Make repository public",
        "Vote for Ana",
        "Withdraw",
    ],
)
def test_a_control_that_acts_for_the_user_asks(name):
    assert in_your_name(name, button=False)


@pytest.mark.parametrize("name", ["Book", "Book now", "Book 22:00 seat", "Reserve a table", "Réserver", "Jetzt buchen"])
def test_a_booking_button_asks_and_a_link_to_the_booking_page_does_not(name):
    assert in_your_name(name, button=True) and not in_your_name(name, button=False)


@pytest.mark.parametrize(
    "name",
    [
        "Report 01",
        "Reports",
        "Report for November",
        "Monthly report",
        "Book 2",
        "Book review",
        "Booking details",
        "Books",
        "Confirm",
        "Cancel",
        "Make a copy",
        "Public profile",
        "Leave a gap",
        "Blocks",
        "Voters",
        "Schedule",
        "Next month",
    ],
)
def test_other_controls_do_not(name):
    assert not in_your_name(name, button=True)


def test_the_gate_asks_for_them_on_every_platform():
    for role, name, asks in [
        ("AXButton", "Book 22:00 seat", True),
        ("button", "Report all reviews as spam", True),
        ("AXLink", "Book now", False),
        ("AXStaticText", "Report abuse", False),
        ("button", "Next", False),
    ]:
        el = dict(n=1, role=role, title=name, x=4, y=4, w=30, h=10)
        t = parse_table(dict(table="t", frame_seq=1, frame=[100, 100], elements=[el]))
        cmd = parse_line("press #1", elements=t)
        assert bool(SafetyGate.floor(cmd)) == asks, name
