"""Words the user adds while a task runs reach it before its next step."""

import asyncio

import pytest

from fallingfast.brain.added import MAX_ADDED, Added, CannotAdd
from fallingfast.providers.fake import FakeProvider
from test_browser_from_the_tray import ask, open_hub
from test_server import send

BLUE = "use the blue one instead"


async def add(end, text=BLUE, **more):
    await send(end.ws, "input.text.append", text=text, add=True, **more)


@pytest.fixture
def seen(monkeypatch):
    """What the planner was sent, turn by turn."""
    contexts, stream = [], FakeProvider.stream

    def look(self, messages, **kw):
        contexts.append(str(messages[-1].content if hasattr(messages[-1], "content") else messages[-1]))
        return stream(self, messages, **kw)

    monkeypatch.setattr(FakeProvider, "stream", look)
    return contexts


def lines(end):
    return [c["line"] for b in end.all("computer.commands") for c in b["cmds"]]


@pytest.mark.parametrize("through_the_app", [False, True])
def test_new_words_close_the_question_and_change_the_task(tmp_path, monkeypatch, seen, through_the_app):
    """The step it asked about does not run, nor what was to follow it."""

    async def go():
        turns = "press shift+delete\npress f5", 'done "blue"'
        async with open_hub(tmp_path, monkeypatch, *turns) as (hub, app, browser), browser() as tabs:
            who = app if through_the_app else tabs
            await tabs.look()
            await ask(who, "clear the red one")
            asked = await who.until("confirm.request")
            await add(who)
            await who.until("confirm.closed", confirm_id=asked["confirm_id"])
            over = await who.ended()
            assert (over["state"], over["title"]) == ("done", "clear the red one"), over
            assert lines(tabs) == ['done "blue"']
            assert BLUE not in seen[0] and BLUE in seen[1], seen
            assert not who.all("error")

    asyncio.run(go())


def test_words_that_come_as_it_ends_are_still_done(tmp_path, monkeypatch, seen):
    from fallingfast.brain.loop import Brain

    async def go():
        async with open_hub(tmp_path, monkeypatch, 'done "red"', 'done "blue"') as (hub, _, browser):
            async with browser() as tabs:
                turns = Brain._turns
                late = [BLUE]

                async def with_words(self, *a):
                    n = await turns(self, *a)
                    if late:
                        self.added.put(late.pop())
                    return n

                monkeypatch.setattr(Brain, "_turns", with_words)
                await tabs.look()
                await ask(tabs, "pick the red one")
                over = await tabs.ended()
                assert over["notes"][-1] == "blue", over
                assert BLUE in seen[-1]

    asyncio.run(go())


def test_words_for_no_task_say_so_and_start_nothing(tmp_path, monkeypatch, seen):
    async def go():
        async with open_hub(tmp_path, monkeypatch, 'done "red"') as (hub, _, browser), browser() as tabs:
            await tabs.look()
            await add(tabs)
            error = await tabs.until("error", code="cannot_add")
            assert "new request" in error["message"]
            await ask(tabs, "pick the red one")
            await tabs.ended()
            await tabs.until("computer.label.updated", label="Listening")
            await add(tabs)
            await tabs.until("error", 2, code="cannot_add")
            await add(tabs, replay=True)
            await tabs.until("error", code="bad_event")
            assert len(seen) == 1

    asyncio.run(go())


def test_it_takes_so_many_words_and_no_more():
    added = Added()
    for bad in ("", "  ", "x" * 2001):
        with pytest.raises(CannotAdd):
            added.put(bad)
    for _ in range(MAX_ADDED):
        added.put(" the\nblue  one ")
    with pytest.raises(CannotAdd):
        added.put("more")
    assert added.join("Pick one").count("the blue one") == MAX_ADDED
    assert added.join("Pick one") == "Pick one"


def test_a_kept_way_gives_way_to_new_words():
    """A replay stops at the next step, and the model that takes over reads the words."""
    from types import SimpleNamespace

    from fallingfast.server import routines
    from fallingfast.types import Frame

    async def go():
        async def now(*_):
            return None

        async def first():
            return Frame(b"", 10, 10, 0.0, seq=1)

        added = Added()
        added.put(BLUE)
        session = SimpleNamespace(guard_tripped=lambda: False, stopping=False)
        brain = SimpleNamespace(
            added=added,
            executor=SimpleNamespace(s=session),
            ring=SimpleNamespace(wait_first=first),
            killswitch=SimpleNamespace(stopped=False),
            interrupted=asyncio.Event(),
            _wait_frames=now,
        )
        step = SimpleNamespace(action="press", resolve=lambda *_: pytest.fail("a step ran"))
        assert await routines._replay(brain, SimpleNamespace(request="pick one", steps=[step])) is None
        assert added.new == [BLUE]  # for the model

    asyncio.run(go())
