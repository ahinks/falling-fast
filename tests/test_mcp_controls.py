"""`fallingfast_observe` gives another AI the app's controls as text, so one
without vision can work too, and `fallingfast_act` takes their numbers only
while they still mean what that AI was shown."""

import asyncio
import json

from mcp import Client

from fallingfast.mcp import build
from test_elements import FIELD, SEARCH, SEND, client, payload
from test_server import frame, send, until


async def controls(ws, s, *elements, table="t1"):
    had = s.elements.received
    await send(ws, "ax.elements", **(payload(*elements) | {"table": table}))
    while s.elements.received == had:
        await asyncio.sleep(0.01)


def test_observe_without_a_picture_lists_the_controls_as_text():
    async def run():
        async with client() as (ws, s), Client(build(s)) as c:
            await controls(ws, s, FIELD, SEARCH, SEND)
            result = await c.call_tool("fallingfast_observe", {"picture": False})
            assert not result.is_error and [p.type for p in result.content] == ["text"]
            seen = json.loads(result.content[0].text)
            assert seen["app"] == "FixtureApp" and "note" not in seen
            assert any(line.startswith("#3 button") and "Send" in line and " @" in line for line in seen["controls"])
            both = await c.call_tool("fallingfast_observe", {})
            assert [p.type for p in both.content] == ["text", "image"]
            assert json.loads(both.content[0].text)["controls"] == seen["controls"]

    asyncio.run(run())


def test_observe_says_why_there_is_no_list():
    async def run():
        async with client(mode="dry-run", target=None) as (ws, s), Client(build(s)) as c:
            result = await c.call_tool("fallingfast_observe", {"picture": False})
            seen = json.loads(result.content[0].text)
            assert "controls" not in seen and "Private" in seen["note"]

    asyncio.run(run())


def test_a_number_that_now_means_another_control_is_refused():
    async def run():
        async with client() as (ws, s), Client(build(s)) as c:
            await controls(ws, s, FIELD, SEARCH, SEND)
            await c.call_tool("fallingfast_observe", {"picture": False})
            # The list changed: #2 is another button now.
            await controls(ws, s, FIELD, SEARCH | {"title": "Delete all"}, SEND, table="t2")
            result = await c.call_tool("fallingfast_act", {"lines": ["press #2"]})
            assert result.is_error and "fallingfast_observe again" in result.content[0].text
            # #1 is still the same field, so it runs with the new table.
            work = asyncio.create_task(c.call_tool("fallingfast_act", {"lines": ['type #1 "Jev"']}))
            cmd = (await until(ws, "computer.commands"))["cmds"][0]
            assert cmd["line"] == 'type #1 "Jev"' and cmd["element"]["table"] == "t2"
            await send(ws, "computer.command.results", results=[dict(cmd_id=cmd["cmd_id"], at=1, ok=True)])
            assert not (await work).is_error

    asyncio.run(run())


def test_observe_after_act_shows_what_came_of_it():
    async def run():
        async with client() as (ws, s), Client(build(s)) as c:
            await controls(ws, s, FIELD, SEARCH, SEND)
            await c.call_tool("fallingfast_observe", {"picture": False})
            work = asyncio.create_task(c.call_tool("fallingfast_act", {"lines": ["press #2"]}))
            cmd = (await until(ws, "computer.commands"))["cmds"][0]
            await send(ws, "computer.command.results", results=[dict(cmd_id=cmd["cmd_id"], at=1, ok=True)])
            await work
            look = asyncio.create_task(c.call_tool("fallingfast_observe", {"picture": False}))
            await asyncio.sleep(0.1)
            assert not look.done(), "the picture from before the press was given out"
            await ws.send(frame())
            await send(ws, "media.frame.meta", seq=18, display=7)
            changed = payload(FIELD | {"value": "Jev"}, SEARCH, SEND) | {
                "table": "t2",
                "frame_seq": s.ring.newest().seq + 1,
            }
            await send(ws, "ax.elements", **changed)
            assert "Jev" in (await look).content[0].text
            # With no newer picture it answers with the newest one.
            s.acted_at = s.clock.now()
            assert "controls" in (await c.call_tool("fallingfast_observe", {"picture": False})).content[0].text

    asyncio.run(run())


def test_a_number_that_moved_to_a_control_with_the_same_name_is_refused():
    first = SEND | {"n": 1, "title": "Delete", "y": 10}
    second = SEND | {"n": 2, "title": "Delete", "y": 50}

    async def run():
        async with client() as (ws, s), Client(build(s)) as c:
            await controls(ws, s, first, second)
            await c.call_tool("fallingfast_observe", {"picture": False})
            # The first row went away: #1 is now the Delete of the second.
            await controls(ws, s, second | {"n": 1}, second | {"n": 2, "y": 90}, table="t2")
            result = await c.call_tool("fallingfast_act", {"lines": ["press #1"]})
            assert result.is_error and "fallingfast_observe again" in result.content[0].text

    asyncio.run(run())


def test_a_batch_that_went_well_is_not_said_again():
    class Said:
        def __init__(self, *replies):
            self.replies = replies

        async def call(self, op, lines):
            return [f"{line} ({reply})" for line, reply in zip(lines, self.replies)]

        async def close(self):
            pass

    async def act(lines, *replies):
        async with Client(build(Said(*replies))) as c:
            return [t.text for t in (await c.call_tool("fallingfast_act", {"lines": lines})).content]

    drags = ["drag 1 1 9 9", "drag 2 2 8 8", "drag 3 3 7 7"]
    assert asyncio.run(act(drags, "ok", "ok", "ok")) == ["all 3 ok"]
    assert asyncio.run(act(drags[:1], "ok")) == ["drag 1 1 9 9 (ok)"]
    # One that failed, and those it kept from running, are to be seen.
    assert asyncio.run(act(drags, "ok", "error: stale_target"))[-1] == "drag 2 2 8 8 (error: stale_target)"
