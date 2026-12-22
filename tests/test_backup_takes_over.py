"""A small or local model works first; the model the user chose takes over, once,
only when that one is stuck or cannot answer.

Offline: fake planners, a recording input backend, no model or real input.
"""

import asyncio

import pytest

from fallingfast.commands import NORM1000
from fallingfast.config import CWD_CONFIG_UNTRUSTED, Config, load_config
from fallingfast.decide.fake import FakeDecider
from fallingfast.providers import backup_provider
from fallingfast.providers.base import ProviderError
from test_brain import _clicks, _live
from test_server import client, send, until
from test_unreadable_reply_retry import Planner

DOWN = ProviderError("HTTP 401 from 127.0.0.1: no")  # not worth a second try
SAME = "click 746 519\n"


class NoVerdict(FakeDecider):
    async def decide(self, questions, **kw):
        return [] if questions[0].name == "step_done" else await super().decide(questions, **kw)


def run(first, second, *, done=0.99, decider=None, make=None, **cfg):
    dry_run = cfg.pop("dry_run", False)
    brain, _, backend, _ = _live(
        "",
        decider=decider or FakeDecider({"risk": 0, "step_done": done}),
        **{"early_done_threshold": None, **cfg},
    )
    brain.cfg.dry_run = dry_run
    brain.provider, backup = Planner(*first), Planner(*second)
    brain.provider.name, backup.name = "ollama:small", "anthropic:strong"
    brain.backup = make or (lambda: backup)
    result = asyncio.run(brain.run("open the report"))
    return result, brain, backup, backend


def context(call) -> str:
    return call["messages"][1].content


@pytest.mark.parametrize(
    ("first", "cfg", "why"),
    [
        ([SAME] * 3, {}, "got stuck"),
        ([DOWN], {}, "could not answer"),
        (["click 1 1\n", "click 300 300\n"], {"max_turns": 2}, "ran out of turns"),
    ],
)
def test_the_backup_finishes_what_the_first_model_could_not(first, cfg, why):
    result, brain, backup, _ = run(first, ["click 100 200\n", 'done "opened"\n'], **cfg)
    assert result.status == "done" and result.summary == "opened", result.error
    assert len(backup.calls) == 2
    told = context(backup.calls[0])
    assert why in told and "do not look for a way around it" in told
    assert any(f"ollama:small {why}, so anthropic:strong took over" in n for n in brain.tasks.notes(1))


def test_the_backup_is_told_what_already_ran_and_gets_turns_of_its_own():
    result, _, backup, backend = run([SAME] * 3, ["click 100 200\n", 'done "opened"\n'], max_turns=3)
    assert result.status == "done" and result.turns == 5 and _clicks(backend) == 3
    assert result.commands >= 3
    assert "click 746 519" in context(backup.calls[0])
    assert "Turn 4 of 6" in context(backup.calls[0])


def test_it_takes_over_once_and_its_own_failure_is_the_one_reported():
    result, _, backup, _ = run([DOWN], [DOWN])
    assert result.status == "error" and result.failed_model == "anthropic:strong"
    assert len(backup.calls) == 1


@pytest.mark.parametrize(
    ("first", "cfg", "status"),
    [
        (['done "opened"\n'], {}, "done"),
        (['say "Which report?"\n'], {}, "asked"),
        ([SAME] * 3, {"dry_run": True}, None),
        # No verdict: the action may have worked, so nobody repeats it.
        (['click 1 1\ntype "x"\ndone "sent"\n'], {"decider": NoVerdict({"risk": 0})}, "unverified"),
    ],
)
def test_nobody_takes_over_a_task_that_ended_another_way(first, cfg, status):
    result, _, backup, _ = run(first, ['done "never"\n'], **cfg)
    assert backup.calls == []
    assert status is None or result.status == status, result.error


def test_nobody_takes_over_after_a_stop():
    brain, _, _, _ = _live("", early_done_threshold=None)

    class Stopping(Planner):
        async def stream(self, messages, **kw):
            brain.killswitch.trigger("Esc twice")
            raise DOWN
            yield ""

    brain.provider, brain.backup = Stopping(), lambda: pytest.fail("asked for the backup")
    result = asyncio.run(brain.run("open the report"))
    assert result.status in ("stopped", "error")


def test_a_backup_that_cannot_start_leaves_the_first_reason():
    def make():
        raise ValueError("no API key for anthropic:strong")

    result, _, _, _ = run([SAME] * 3, [], make=make)
    assert result.status == "stuck"
    assert "click 746 519" in result.error and "no API key for anthropic:strong" in result.error


def test_the_backup_points_in_its_own_coordinates():
    grid = Planner("click 500 500\n", 'done "opened"\n')
    grid.coordinate_space = NORM1000
    _, brain, _, _ = run([DOWN], [], make=lambda: grid)
    assert brain.space == NORM1000


def test_only_the_user_can_name_a_backup(monkeypatch):
    assert Config().backup_provider == "" and backup_provider(Config()) is None
    assert "backup_provider" in CWD_CONFIG_UNTRUSTED  # it gets the screen
    monkeypatch.setenv("FALLINGFAST_BACKUP_PROVIDER", "anthropic:claude-haiku-5-5")
    assert load_config().backup_provider == "anthropic:claude-haiku-5-5"
    same = Config(provider="openai:x", backup_provider="openai:x")
    assert backup_provider(same) is None


def test_a_backup_without_a_key_says_so(monkeypatch):
    monkeypatch.delenv("ANTHROPIC_API_KEY", raising=False)
    with pytest.raises(ValueError, match="no API key for anthropic:x"):
        backup_provider(Config(backup_provider="anthropic:x"))()


def test_a_session_uses_it_for_tasks_but_not_for_a_model_the_caller_picked():
    async def go():
        async with client() as (ws, s):
            s.cfg.backup_provider = "fake:demo"
            assert s.brain(planning=True).backup is not None
            assert s.brain("fake", planning=True).backup is None
            assert s.brain().backup is None

    asyncio.run(go())


def test_the_app_is_told_who_may_take_over():
    from fallingfast.server import Hub
    from ws_test_server import APP_OWNER_TOKEN, owner_fields, socket_dir, ws_connection

    async def go(backup):
        cfg = Config(provider="fake", decider="fake", stt="off", backup_provider=backup)
        hub = Hub(cfg, owner_token=APP_OWNER_TOKEN)
        with socket_dir() as tmp:
            async with ws_connection(hub.websocket, tmp + "/ws") as ws:
                await send(ws, "session.create", mode="dry-run", modes=["dry-run"], **owner_fields(APP_OWNER_TOKEN))
                return await until(ws, "session.created", brain="fallingfast/0.2")

    assert asyncio.run(go("anthropic:x"))["backup"] == "anthropic:x"
    assert "backup" not in asyncio.run(go(""))
