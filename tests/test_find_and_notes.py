"""`find "words"` on a web page, and how much of its notes a task sees."""

import asyncio
from types import SimpleNamespace

import pytest

from fallingfast.act.executor import ExecResult
from fallingfast.brain.prompt import MAX_NOTES_CHARS, build_context, system_prompt
from fallingfast.commands import Command, LineParser, Rejected, parse_line
from fallingfast.server.dispatch import recoverable
from test_brain import make


def test_find_takes_a_few_quoted_words():
    cmd = parse_line('find "opening hours"')
    assert isinstance(cmd, Command) and cmd.verb == "find" and cmd.args == {"text": "opening hours"}
    assert parse_line("find the button and press it") is None, "prose"
    for bad in ('find ""', 'find "' + "x" * 121 + '"'):
        assert isinstance(parse_line(bad), Rejected), bad


@pytest.mark.parametrize("find", [True, False])
def test_find_is_for_clients_that_have_it(find):
    parser = LineParser(width=100, height=100, find=find)
    assert len(parser.feed('find "opening hours"\n')) == find
    assert ('find "words"' in system_prompt(platform="linux", elements=True, find=find)) == find
    assert 'find "words"' in system_prompt(browser=True)
    assert 'find "words"' not in system_prompt(platform="linux", guide=True, find=find)


def test_words_that_are_not_there_do_not_end_the_task():
    for mode in ("background", "drive"):
        assert "not here" in recoverable("words_not_found", mode)
        assert "Use scroll" in recoverable("cannot_scroll_to", mode)
    assert recoverable("stale_target", "drive") is None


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


def test_a_place_found_is_looked_at_before_the_next():
    """A second `find` scrolled away from what the first had found, so a small
    model never saw it and searched for both until its turns were gone."""
    brain, provider, _, _ = make(
        ['find "gone"\nfind "heating"\nfind "heating"\nfind "warranty"\nsay "x"\n', 'done "ok"\n'],
        find=True,
        verify_done=False,
    )
    brain.stops_on_refused_line = False  # as with a client: words that are not there do not end a task
    ran = []

    async def execute(cmd, frame):
        if cmd.verb == "find":
            ran.append(cmd.args["text"])
        if cmd.args["text"] == "gone":
            return ExecResult(cmd, error="words_not_found")
        return ExecResult(cmd, found=(1, 2))

    brain.executor.execute = execute
    result = asyncio.run(brain.run("test"))
    assert result.status == "done", result.error
    assert ran == ["gone", "heating", "heating"], "the same words again go to the next place"
    told = provider.calls[1]["messages"][-1].content
    assert 'find "heating": place 1 of 2' in told
    assert "The 2 line(s) after the place found did not run: 'find \"warranty\"'" in told


def test_the_same_find_goes_on_to_the_last_place_and_no_further():
    """`find` says "the same line again goes to the next" and the third one was
    skipped as a repeat: the date a task asked for was at the third place."""
    line = 'find "0.20.5"\n'
    brain, provider, _, _ = make([line] * 6 + ['done "ok"\n'], find=True, verify_done=False, max_turns=8)
    ran = []

    async def execute(cmd, frame):
        ran.append(cmd.args["text"])
        return ExecResult(cmd, found=((len(ran) - 1) % 3 + 1, 3))

    brain.executor.execute = execute
    asyncio.run(brain.run("test"))
    told = [c["messages"][-1].content for c in provider.calls]
    assert "place 3 of 3" in told[3]
    assert not any("exactly the same actions" in t for t in told[:4])
    assert len(ran) < 6, "round and round is still a repeat"
