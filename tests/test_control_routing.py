"""MCP control routing across several open app sessions.

Control requests go to the oldest open session; when it closes, the next
oldest takes over; with none open the answer is "offline".
"""

from __future__ import annotations

import asyncio
import json

from fallingfast import server
from fallingfast.config import Config


class FakeSession:
    def __init__(self, name):
        self.name = name

    async def call(self, **req):
        return {"from": self.name, "req": req}


async def ask(hub, payload):
    async def handler(reader, writer):
        await hub.control(reader, writer)

    listener = await asyncio.start_server(handler, "127.0.0.1", 0)
    port = listener.sockets[0].getsockname()[1]
    reader, writer = await asyncio.open_connection("127.0.0.1", port)
    try:
        writer.write((json.dumps(payload) + "\n").encode())
        await writer.drain()
        return json.loads(await reader.readline())
    finally:
        writer.close()
        listener.close()
        await listener.wait_closed()


def test_control_goes_to_the_oldest_session():
    async def run():
        hub = server.Hub(Config())
        first, second = FakeSession("first"), FakeSession("second")
        hub.sessions[first] = None
        hub.sessions[second] = None
        result = await ask(hub, {"op": "tasks"})
        assert result == {"value": {"from": "first", "req": {"op": "tasks"}}}

    asyncio.run(run())


def test_control_moves_on_when_the_oldest_closes():
    async def run():
        hub = server.Hub(Config())
        first, second = FakeSession("first"), FakeSession("second")
        hub.sessions[first] = None
        hub.sessions[second] = None
        hub.sessions.pop(first)
        result = await ask(hub, {"op": "tasks"})
        assert result == {"value": {"from": "second", "req": {"op": "tasks"}}}

    asyncio.run(run())


def test_no_session_is_still_offline():
    async def run():
        hub = server.Hub(Config())
        assert await ask(hub, {"op": "tasks"}) == {"offline": True}

    asyncio.run(run())


class FakeBrowser(FakeSession):
    """A browser helper: its own task 1 is the user's, tasks another AI gave it are in `handed`."""

    def __init__(self, hub, name="browser", why=None, answers=True):
        super().__init__(name)
        self.hub, self.why, self.answers = hub, why, answers
        self.capabilities, self.handed, self.current, self.stops = {"handover"}, set(), 1, 0

    async def emit(self, kind, **data):
        assert kind == "handover.request"
        if self.answers:
            self.hub.taken(self, data["request_id"], self.why)

    async def call(self, op, **args):
        if op == "run_task":
            self.current = 7
            return {"task_id": 7, "ran": args}
        if op == "tasks":
            return [{"task_id": 1, "title": "the user's own"}, *({"task_id": i} for i in sorted(self.handed))]
        return {"op": op, **args}

    async def stop(self):
        self.stops += 1


BROWSER_TASK = {"op": "run_task", "text": "find a train", "place": "browser"}


def test_a_browser_task_needs_the_browser_and_the_users_yes(monkeypatch):
    monkeypatch.setattr(server, "HAND_OVER_S", 0.05)

    async def run():
        hub = server.Hub(Config())
        app = FakeSession("app")
        hub.sessions[app] = None
        assert "side panel" in (await ask(hub, BROWSER_TASK))["error"]
        assert "screen or browser" in (await ask(hub, {**BROWSER_TASK, "place": "moon"}))["error"]
        for why, says in (("off", "has not let"), ("busy", "busy"), ("failed", "could not open")):
            hub.browsers = {FakeBrowser(hub, why=why): None}
            assert says in (await ask(hub, BROWSER_TASK))["error"]
        hub.browsers = {FakeBrowser(hub, answers=False): None}
        assert "could not open" in (await ask(hub, BROWSER_TASK))["error"]
        assert not hub._hand_overs
        # One browser says no, another may say yes.
        hub.browsers = {FakeBrowser(hub, why="off"): None, FakeBrowser(hub): None}
        assert (await ask(hub, BROWSER_TASK))["value"]["id"] == 7

    asyncio.run(run())


def test_another_ai_sees_and_stops_only_the_browser_tasks_it_gave():
    async def run():
        hub = server.Hub(Config())
        app, mine, theirs = FakeSession("app"), FakeBrowser(hub, why="busy"), FakeBrowser(hub)
        app.call = lambda op, **args: asyncio.sleep(0, [{"task_id": 3}] if op == "tasks" else {"app": op})
        hub.sessions[app] = None
        hub.browsers = {mine: None, theirs: None}
        await ask(hub, BROWSER_TASK)
        assert (await ask(hub, {"op": "tasks"}))["value"] == [{"task_id": 3}, {"task_id": 7}]
        assert (await ask(hub, {"op": "task_status", "id": 7}))["value"] == {"op": "task_status", "id": 7}
        assert (await ask(hub, {"op": "task_status", "id": 1}))["value"] == {"app": "task_status"}  # not the user's
        await ask(hub, {"op": "stop"})
        assert (mine.stops, theirs.stops) == (0, 1)
        theirs.current = 8  # the user typed there since
        await ask(hub, {"op": "stop"})
        assert theirs.stops == 1

    asyncio.run(run())


def test_without_the_app_a_browser_task_never_runs_on_the_screen(monkeypatch, tmp_path):
    import pytest

    from fallingfast import mcp

    monkeypatch.setattr(mcp, "socket_path", lambda port: str(tmp_path / "none.sock"))
    bridge = mcp.Bridge()
    with pytest.raises(ValueError, match="not running"):
        asyncio.run(bridge.call("run_task", text="x", place="browser"))
    assert bridge.local is None
