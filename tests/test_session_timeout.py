import asyncio
from types import SimpleNamespace
from unittest.mock import AsyncMock

from fallingfast.config import DEFAULT_MAX_SECONDS, LOCAL_MAX_SECONDS, Config
from fallingfast.server.session import Session


def test_session_timeout_reports_a_stopped_task_with_a_timeout_reason():
    async def run():
        session = Session(Config(max_seconds=0))
        session.emit = AsyncMock()
        task = session.tasks.add("offline test", activate=True)
        session.current = task.id

        async def wait_for_model(_):
            await asyncio.Event().wait()

        try:
            await session.plan(SimpleNamespace(run=wait_for_model), task)
            session.emit.assert_any_await("error", code="timeout", message="Task exceeded its time limit")
            assert session.describe(session.tasks.get(task.id))["state"] == "stopped"
            assert session.tasks.notes(task.id) == ["Task exceeded its time limit"]
            assert session.current is None
            assert session.status == "Listening"
        finally:
            await session.close()

    asyncio.run(run())


def test_a_model_on_this_computer_gets_longer_unless_the_user_set_a_limit():
    def limit(provider, **more):
        return Config(provider=provider, **more).seconds_for_a_task()

    assert limit("anthropic:any") == DEFAULT_MAX_SECONDS == 120
    assert limit("ollama:any") == LOCAL_MAX_SECONDS == 300
    assert limit("ollama:any", base_urls={"ollama": "http://192.168.1.5:11434"}) == 120, "another computer"
    assert limit("ollama:any", max_seconds=45) == 45
    assert limit("nonsense") == 120
