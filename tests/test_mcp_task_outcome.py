"""MCP task status: how a task ended (public #1164), and task ids that never
answer for another task (public #1159).

#1164: a run that ends on a question to the user ("asked", #94) leaves the
task "done", like a finished one, so an MCP client could not tell "Falling Fast
needs your answer" from "Falling Fast finished". The MCP read paths now add an
`outcome`; state, notes and ids are unchanged, and the app's task.updated
schema stays as it is.

#1159 / public #1178 review (Theskr142): TaskStore.add made the active task
queued before asking for the new id, so an id that failed left it queued in
an open transaction the next write committed. The id now comes first, and
both changes go in one transaction.

Offline: a Session with a fake run, no app, model, capture or input.
"""

import asyncio
import json
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from fallingfast.brain import RunResult
from fallingfast.config import Config
from fallingfast.server import Hub
from fallingfast.server.session import Session
from fallingfast.tasks import TaskStore


def finish(session, task, status, summary):
    async def run_once(_):
        return RunResult(status, summary=summary, turns=1)

    brain = SimpleNamespace(run=run_once, cfg=SimpleNamespace(guide=False), said=[])
    return session.plan(brain, task)


def with_session(body):
    async def run():
        session = Session(Config())
        session.emit = AsyncMock()
        try:
            await body(session)
        finally:
            await session.close()

    asyncio.run(run())


@pytest.mark.parametrize(
    "status, summary, outcome, state",
    [
        ("asked", "Which folder?", "needs_input", "done"),
        ("done", "Which folder?", "completed", "done"),  # same summary: only the outcome differs
        ("done", "Unable to complete task: the login page did not accept it.", "stopped", "done"),
        ("done", "I could not log in.", "stopped", "done"),
        ("done", "Saved as lake.png. Partly done: the sun is there. Not done: the boat.", "stopped", "done"),
        ("done", "Send needs your yes, so I have not done it. Please confirm.", "stopped", "done"),
        ("done", "Your list. Done: dishes. Not done: laundry.", "completed", "done"),  # an answer
        ("done", "Could not find a cheaper flight: 42 euros is the lowest.", "completed", "done"),  # an answer
        ("done", "The form was not completed by Ann yet.", "completed", "done"),
        ("failed", "it broke", "stopped", "stopped"),
    ],
)
def test_the_mcp_status_says_how_a_task_ended(status, summary, outcome, state):
    async def body(session):
        task = session.tasks.add("Prepare a draft", activate=True)
        session.current = task.id
        await finish(session, task, status, summary)
        for got in (await session.call("task_status", id=task.id), (await session.call("tasks"))[0]):
            assert got["outcome"] == outcome and got["state"] == state and got["task_id"] == task.id
        # The app's task.updated is unchanged: no outcome there.
        assert "outcome" not in session.describe(session.tasks.get(task.id))

    with_session(body)


def test_a_running_or_queued_task_has_no_outcome_yet():
    async def body(session):
        a = session.tasks.add("first", activate=True)
        b = session.tasks.add("second")
        assert (await session.call("task_status", id=a.id))["outcome"] is None
        assert (await session.call("task_status", id=b.id))["outcome"] is None

    with_session(body)


@pytest.mark.parametrize("event", ["task.finish", "task.dismiss"])
def test_the_user_closing_an_asked_task_ends_needs_input(event):
    async def body(session):
        task = session.tasks.add("Prepare a draft", activate=True)
        session.current = task.id
        await finish(session, task, "asked", "Which folder?")
        assert (await session.call("task_status", id=task.id))["outcome"] == "needs_input"
        session.current = None
        await session.receive(json.dumps({"type": event, "data": {"task_id": task.id}}))
        expected = "completed" if event == "task.finish" else "stopped"
        assert (await session.call("task_status", id=task.id))["outcome"] == expected

    with_session(body)


def test_an_unknown_id_is_an_error_never_another_task():
    async def body(session):
        task = session.tasks.add("mine", activate=True)
        with pytest.raises(ValueError, match="unknown task"):
            await session.call("task_status", id=task.id + 1)

    with_session(body)


# ------------------------------------------------ TaskStore.add ordering


def failing_id():
    raise PermissionError("the counter file is open in another process")


def test_a_failed_id_leaves_the_active_task_and_database_unchanged():
    store = TaskStore()
    a = store.add("A", activate=True)
    store.next_id = failing_id
    with pytest.raises(PermissionError):
        store.add("B", activate=True)
    assert store.active().id == a.id and store.get(a.id).status == "active"
    assert not store.db.in_transaction
    assert [t.title for t in store.list()] == ["A"]  # B was never created
    # A later note still goes to A, and is committed with A still active.
    store.note("still here")
    assert store.notes(a.id) == ["still here"]
    assert store.get(a.id).status == "active"


def test_adding_a_second_task_without_activating_leaves_the_first_alone():
    store = TaskStore()
    a = store.add("A", activate=True)
    b = store.add("B")
    assert store.get(a.id).status == "active" and store.get(b.id).status == "queued"


def test_activating_a_second_task_queues_the_first_in_one_step():
    store = TaskStore()
    a = store.add("A", activate=True)
    b = store.add("B", activate=True)
    assert store.get(a.id).status == "queued" and store.get(b.id).status == "active"
    assert not store.db.in_transaction


# ------------------------------------------------ ids never 0


def test_a_zero_random_block_still_starts_ids_at_one(monkeypatch):
    import fallingfast.server as server

    monkeypatch.setattr(server, "_PROCESS_TASK_BASE", 0)
    monkeypatch.setattr(server, "_HUB_TASK_BLOCKS", iter([0]))
    hub = Hub(Config())
    assert hub.task_ids() == 1


# --------------------------------------------------------- wait_s: one call, not a poll per look


def test_run_task_waits_for_the_end_and_returns_the_outcome(monkeypatch):
    async def slow(self, b, t, routine=None):
        await asyncio.sleep(0.2)
        self.tasks.note("ok", t.id)
        self.tasks.done(t.id)
        self.current = None

    monkeypatch.setattr(Session, "plan", slow)
    monkeypatch.setattr(Session, "brain", lambda self, *a, **k: SimpleNamespace(cfg=SimpleNamespace(guide=False)))

    async def body(session):
        session.capture = SimpleNamespace(stop=lambda: None)  # no screen here
        session.cfg.provider = "fake:demo"
        started = await session.call("run_task", text="tidy the desk")
        assert started["state"] == "active" and "outcome" not in started, "without wait_s nothing changes"
        waited = await session.call("task_status", id=started["task_id"], wait_s=5)
        assert waited["outcome"] == "completed" and waited["notes"] == ["ok"]
        both = await session.call("run_task", text="tidy the shelf", wait_s=5)
        assert both["outcome"] == "completed" and both["task_id"] != started["task_id"]
        running = await session.call("run_task", text="tidy the attic", wait_s=0.01)
        assert running["outcome"] is None, "still running when the wait is over"

    with_session(body)


@pytest.mark.parametrize("wait_s", [-1, 241, True, "5", float("nan")])
def test_a_wait_outside_its_range_is_refused(wait_s):
    async def body(session):
        t = session.tasks.add("x", activate=True)
        with pytest.raises(ValueError, match="wait_s"):
            await session.call("task_status", id=t.id, wait_s=wait_s)
        session.start = AsyncMock()
        with pytest.raises(ValueError, match="wait_s"):
            await session.call("run_task", text="x", wait_s=wait_s)
        session.start.assert_not_called()

    with_session(body)
