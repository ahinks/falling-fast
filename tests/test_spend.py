"""The daily spend limit (spend.py): reported costs only, asks before more."""

import asyncio
import json
import multiprocessing
import sqlite3
from datetime import date

import pytest

import test_task_usage as tu
from fallingfast import spend
from fallingfast.config import ConfigError, load_config
from fallingfast.decide.base import Answer
from fallingfast.server import session as server_session
from fallingfast.server.session import LiveStartError
from fallingfast.usage import UsageSink
from test_instant import send
from test_task_usage import ReportingFake
from test_workflows import client


def ledger(tmp_path, day=(date(2026, 1, 1),)):
    return spend.Ledger(tmp_path / "s.sqlite", lambda: day[0])


def test_unknown_cost_is_never_counted_as_zero(tmp_path):
    book = ledger(tmp_path)
    book.record(1, 0.25)
    book.record(2, None)
    book.record(1, float("nan"))
    book.record(1, True)
    assert book.today() == spend.Day(usd=0.25, unpriced=4)
    asked = spend.question(book.today(), 0.2)
    assert "$0.25 today" in asked and "4 more model calls reported no price" in asked
    assert "reported no price" not in spend.question(spend.Day(usd=1.5), 1)


def test_a_new_day_starts_at_nothing_and_another_process_sees_the_sum(tmp_path):
    day = [date(2026, 1, 1)]
    ledger(tmp_path, day).record(1, 3.0)
    assert ledger(tmp_path, day).today().usd == 3.0
    day[0] = date(2026, 1, 2)
    assert ledger(tmp_path, day).today() == spend.Day()


def test_a_ledger_that_cannot_be_written_never_fails_the_call(tmp_path):
    (tmp_path / "file").write_text("x")
    spend.Ledger(tmp_path / "file" / "s.sqlite").record(1, 1.0)
    (tmp_path / "bad.sqlite").write_text("not a database, but long enough to look like one " * 20)
    spend.Ledger(tmp_path / "bad.sqlite").record(1, 1.0)


def test_absorbed_speech_is_in_the_ledger_once():
    seen = []
    speech, task = UsageSink(lambda *a: seen.append(a)), UsageSink(lambda *a: seen.append(a))
    speech.record("stt", audio_s=1.0, cost_usd=0.01)
    task.absorb(speech)
    task.record("planner", input_tokens=1, output_tokens=1, cost_usd=0.02)
    assert seen == [(1, 0.01), (1, 0.02)] and task.cost_usd == pytest.approx(0.03)


@pytest.mark.parametrize("bad", ["-1", "nan", "inf"])
def test_a_limit_that_makes_no_sense_is_refused(monkeypatch, bad):
    monkeypatch.setenv("FALLINGFAST_DAILY_SPEND_CAP_USD", bad)
    with pytest.raises(ConfigError, match="(?i)daily_spend_cap_usd"):
        load_config()


def run_tasks(monkeypatch, tmp_path, answers, *, cap=0.5, cost=0.6, tasks=2, script=None, off=False):
    """`tasks` tasks whose planner calls cost `cost` each; `answers` to the
    questions asked. Returns (questions, the tasks' last updates, provider)."""
    real = tu.Config

    def config(**kw):
        return real(**kw, data_dir=str(tmp_path), daily_spend_cap_usd=cap, confirmations=not off)

    monkeypatch.setattr(tu, "Config", config)
    provider = ReportingFake(script or ['done "ok"\n'] * tasks, [dict(input_tokens=1, output_tokens=1, cost_usd=cost)])
    asked, ends, answers = [], [], list(answers)

    async def go():
        async with tu.session(monkeypatch, provider) as ws, asyncio.timeout(20):
            for i in range(tasks):
                await send(ws, "input.text.append", text=f"show me dry run {i}")
                while len(ends) == i:
                    event = json.loads(await ws.recv())
                    data = event["data"]
                    if event["type"] == "computer.commands":
                        results = [dict(cmd_id=c["cmd_id"], at=1, ok=True) for c in data["cmds"]]
                        await send(ws, "computer.command.results", results=results)
                    elif event["type"] == "confirm.request":
                        asked.append(data["summary"])
                        await send(ws, "confirm.reply", confirm_id=data["confirm_id"], approved=answers.pop(0))
                    elif event["type"] == "task.updated" and data["state"] in ("done", "stopped"):
                        ends.append(data)

    asyncio.run(go())
    return asked, ends, provider


def test_spend_cap_pauses_and_asks(monkeypatch, tmp_path):
    # Even with the other prompts off: this one is about money.
    asked, ends, provider = run_tasks(monkeypatch, tmp_path, [False], off=True)
    assert len(asked) == 1 and "$0.60 today" in asked[0] and "limit is $0.50" in asked[0]
    assert [e["state"] for e in ends] == ["done", "stopped"]
    assert len(provider.calls) == 1, "No: the second task never reached the model"


def test_one_yes_buys_one_more_limit(monkeypatch, tmp_path):
    asked, ends, provider = run_tasks(monkeypatch, tmp_path, [True, False], cost=0.3, tasks=5)
    # 0.3, 0.6: ask, yes (up to 1.1). 0.9, 1.2: ask, no.
    assert len(asked) == 2 and len(provider.calls) == 4
    assert [e["state"] for e in ends] == ["done"] * 4 + ["stopped"]


def test_a_long_task_is_asked_between_its_turns(monkeypatch, tmp_path):
    asked, ends, provider = run_tasks(
        monkeypatch, tmp_path, [False], tasks=1, script=["move 5 5\n", "move 6 6\n", 'done "ok"\n']
    )
    assert len(asked) == 1 and len(provider.calls) == 1 and ends[0]["state"] == "stopped"


def test_no_limit_keeps_no_costs(monkeypatch, tmp_path):
    asked, ends, _ = run_tasks(monkeypatch, tmp_path, [], cap=0)
    assert not asked and [e["state"] for e in ends] == ["done", "done"]
    assert not (tmp_path / spend.FILE_NAME).exists()


def test_a_model_that_names_no_price_never_asks_and_is_told_apart(monkeypatch, tmp_path):
    asked, _, _ = run_tasks(monkeypatch, tmp_path, [], cost=None)
    assert not asked and spend.Ledger.in_data_dir(tmp_path).today() == spend.Day(0.0, 2)


class PaidDecider:
    name, text_only = "paid", False

    def __init__(self):
        self.calls = 0

    async def decide(self, questions, *, usage=None, **kwargs):
        self.calls += 1
        if usage is not None:
            usage.record("decider", input_tokens=1, output_tokens=1, cost_usd=0.5)
        return [Answer(q.name, q.kind, score=0) for q in questions]


@pytest.mark.parametrize("op", ["act", "live_act", "insert", "decide"])
def test_a_paid_call_outside_a_task_counts_and_stops_at_the_limit(monkeypatch, tmp_path, op):
    decider = PaidDecider()
    monkeypatch.setattr(server_session, "get_decider", lambda *a, **k: decider)

    async def go():
        async with client(tmp_path, mode="background") as (fake, s):
            s.spend_cap = 1.0
            s.ledger = spend.Ledger.in_data_dir(tmp_path)
            s.spent = s.ledger.record
            asked, errors = [], []

            async def app():
                async for raw in fake.ws:
                    ev = json.loads(raw)
                    d = ev["data"]
                    if ev["type"] == "confirm.request":
                        asked.append(d["summary"])
                        s.resolve(d["confirm_id"], False)
                    elif ev["type"] == "computer.commands":
                        for c in d["cmds"]:
                            s.resolve(c["cmd_id"], dict(cmd_id=c["cmd_id"], at=1, ok=True))
                    elif ev["type"] == "error":
                        errors.append(d["message"])

            fake.task.cancel()
            reader = asyncio.create_task(app())

            async def once():
                if op == "act":
                    return await s.call("act", lines=["click 10 10"])
                if op == "live_act":
                    return await s.live_act(["click 10 10"])
                if op == "insert":
                    await s.insert_answer("hello")
                    await s.job
                    return []
                return await s.call("decide", questions=[dict(name="q", kind="predicate", instructions="?")])

            for _ in range(2):
                await once()
            assert decider.calls == 2 and s.ledger.today().usd == 1.0 and not asked
            refused = "your daily limit of $1.00 is reached"
            if op in ("act", "decide"):
                with pytest.raises(ValueError, match="daily limit of"):
                    await once()
            elif op == "live_act":
                assert await once() == ["denied: " + refused]
            else:
                await once()
                await asyncio.sleep(0.05)
                assert refused in errors
            assert decider.calls == 2 and len(asked) == 1 and "limit is $1.00" in asked[0]
            assert s.ledger.today().usd == 1.0
            reader.cancel()

    asyncio.run(go())


def test_live_does_not_start_at_the_limit(tmp_path):
    async def go():
        async with client(tmp_path) as (fake, s):
            s.spend_cap = 1.0
            s.ledger = spend.Ledger.in_data_dir(tmp_path)
            s.ledger.record(1, 1.0)
            with pytest.raises(LiveStartError, match="daily limit"):
                await s.live_start("fake:live")
            assert s.live is None

    asyncio.run(go())


def test_two_sessions_saying_yes_at_once_allow_one_limit(tmp_path):
    day = [date(2026, 1, 1)]
    one, two = ledger(tmp_path, day), ledger(tmp_path, day)
    one.record(1, 7.0)
    asked_one, asked_two = one.today(), two.today()
    one.allow_from(asked_one.usd)
    two.allow_from(asked_two.usd)
    assert one.today().extra == 7.0
    # Answered after midnight: the new day does not get yesterday's spend.
    day[0] = date(2026, 1, 2)
    one.record(1, 0.5)
    one.allow_from(asked_one.usd)
    assert one.today().extra == 0.5


def _spend(path):
    book = spend.Ledger(path)
    for _ in range(100):
        book.record(1, 0.25)
    for _ in range(20):  # a file that was busy for the last one
        if book._owed:
            book.today()


def test_a_cost_the_file_would_not_take_is_counted_and_written_later(tmp_path, monkeypatch):
    day = [date(2026, 1, 1)]
    book, other = ledger(tmp_path, day), ledger(tmp_path, day)
    book.record(1, 1.0)
    real, tries = book._open, []

    def busy():
        tries.append(1)
        if len(tries) < 4:
            raise sqlite3.OperationalError("database is locked")
        return real()

    monkeypatch.setattr(book, "_open", busy)
    book.record(1, 2.0)
    book.record(3, None)
    assert other.today() == spend.Day(1.0, 0, 0.0)
    # Asked while the write still fails: the limit counts them all the same.
    assert (book.today().usd, book.today().unpriced) == (3.0, 3)
    assert other.today() == spend.Day(3.0, 3, 0.0)
    # A Yes is for everything spent so far, also what was not written yet.
    tries.clear()
    book.record(1, 4.0)
    tries.extend([0] * 3)
    book.allow_from(7.0)
    assert other.today() == spend.Day(7.0, 3, 7.0)
    day[0] = date(2026, 1, 2)
    assert book.today() == spend.Day()


def test_processes_writing_at_once_lose_nothing(tmp_path):
    path = tmp_path / "s.sqlite"
    workers = [multiprocessing.get_context("spawn").Process(target=_spend, args=(path,)) for _ in range(4)]
    for w in workers:
        w.start()
    for w in workers:
        w.join(60)
        assert w.exitcode == 0
    assert spend.Ledger(path).today().usd == 100.0
