"""The screenshot loop Falling Fast is compared with (scripts/bench_screenshots.py)."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))

import bench_screenshots as bs  # noqa: E402


def test_actions_are_read_in_order_up_to_done():
    reply = (
        'click 10 20\ntype "It\'s \\"fine\\""\nkey Control+a\nchoose 5 6 "Europe/Berlin"\ndone "All set."\nclick 1 1'
    )
    actions, answer, wrong = bs.parse(reply)
    assert actions == [["click", 10, 20, 1], ["type", 'It\'s "fine"'], ["key", "Control+a"], ["choose", 5, 6, "Europe/Berlin"]]  # fmt: skip
    assert (answer, wrong) == ("All set.", None)


def test_what_cannot_be_read_is_told_to_the_model():
    assert bs.parse("I will click it")[2].startswith("no such action")
    assert bs.parse("click here")[2].startswith("could not read")
    assert bs.parse("")[2] == "no action given"
