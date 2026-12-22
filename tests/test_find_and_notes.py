"""`find "words"` on a web page, and how much of its notes a task sees."""

from types import SimpleNamespace

import pytest

from fallingfast.brain.prompt import MAX_NOTES_CHARS, build_context, system_prompt
from fallingfast.commands import Command, LineParser, Rejected, parse_line
from fallingfast.server.dispatch import recoverable


def test_find_takes_a_few_quoted_words():
    cmd = parse_line('find "opening hours"')
    assert isinstance(cmd, Command) and cmd.verb == "find" and cmd.args == {"text": "opening hours"}
    assert parse_line("find the button and press it") is None, "prose"
    for bad in ('find ""', 'find "' + "x" * 121 + '"'):
        assert isinstance(parse_line(bad), Rejected), bad


@pytest.mark.parametrize("browser", [True, False])
def test_only_a_page_can_be_searched(browser):
    parser = LineParser(width=100, height=100, browser=browser)
    assert len(parser.feed('find "opening hours"\n')) == browser
    assert ('find "words"' in system_prompt(browser=browser)) == browser


def test_words_that_are_not_there_do_not_end_the_task():
    assert "not on this page" in recoverable("words_not_found", "background")


def context(notes):
    frame = SimpleNamespace(width=100, height=100, t=0.0, display=None)
    return build_context(
        task="t", frame=frame, turn=1, max_turns=2, held="none", confirmed=[], feedback=[], notes=notes
    )


def test_a_comparison_keeps_its_first_finding():
    notes = [f"shop {i} asks {i * 7} euros" for i in range(20)]
    line = next(x for x in context(notes).splitlines() if x.startswith("Notes: "))
    assert line == "Notes: " + " | ".join(notes)


def test_long_notes_drop_the_oldest_and_keep_one():
    notes = ["a" * 900, "b" * 900, "c" * 900]
    line = next(x for x in context(notes).splitlines() if x.startswith("Notes: "))
    assert line == "Notes: " + " | ".join(notes[1:]) and len(line) <= MAX_NOTES_CHARS + 10
    assert "d" * 5000 in context(["short", "d" * 5000])
