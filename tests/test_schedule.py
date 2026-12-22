"""Timed requests and watches: the grammar, the file, and what happens when
their time comes. A fake clock; no model is ever called while anything waits."""

import asyncio
import json
import stat
import sys
import time
from datetime import datetime
from io import BytesIO

import pytest
from PIL import Image
from test_protocol_spec import FakeWS, envelope, errors
from test_server import client, send
from ws_test_server import APP_OWNER_TOKEN

from fallingfast import schedule
from fallingfast.config import Config
from fallingfast.datadir import stores
from fallingfast.schedule import MAX_ENTRIES, Phrase, ScheduleError, parse
from fallingfast.server import Hub
from fallingfast.server.scheduler import FIRST_LOOK_S, LOOK_S, WATCH_S, Scheduler
from fallingfast.server.session import HEADER, Session


def at(*args) -> float:
    return datetime(*args).timestamp()


NOON = (2026, 12, 22, 14, 0)  # a Tuesday


class FakeClock:
    def __init__(self, *start):
        self.t = at(*(start or NOON))
        self.m = 1000.0

    def wall(self):
        return self.t

    def mono(self):
        return self.m

    def sleep(self, seconds):
        self.t += seconds
        self.m += seconds


# ------------------------------------------------------------------ the words
@pytest.mark.parametrize(
    "text, kind, message, due",
    [
        ("remind me in 20 minutes to call Ana", "remind", "call Ana", at(2026, 12, 22, 14, 20)),
        ("Remind me to call Ana in 20 minutes.", "remind", "call Ana", at(2026, 12, 22, 14, 20)),
        ("in 5 minutes open Files", "run", "open Files", at(2026, 12, 22, 14, 5)),
        ("In five minutes, open Files", "run", "open Files", at(2026, 12, 22, 14, 5)),
        ("in an hour and a half remind me to stretch", "remind", "stretch", at(2026, 12, 22, 15, 30)),
        ("remind me in 1 hour and 30 minutes to stretch", "remind", "stretch", at(2026, 12, 22, 15, 30)),
        ("at 17:30 run workflow report", "run", "run workflow report", at(2026, 12, 22, 17, 30)),
        ("at 17 30 run workflow report", "run", "run workflow report", at(2026, 12, 22, 17, 30)),
        ("at 5 pm open Files", "run", "open Files", at(2026, 12, 22, 17)),
        ("at 5 p.m. open Files", "run", "open Files", at(2026, 12, 22, 17)),
        ("at 5 in the afternoon open Files", "run", "open Files", at(2026, 12, 22, 17)),
        ("at half past 9 open Files", "run", "open Files", at(2026, 12, 22, 21, 30)),
        ("at quarter to nine in the morning open Files", "run", "open Files", at(2026, 12, 23, 8, 45)),
        ("at 09:30 open Files", "run", "open Files", at(2026, 12, 23, 9, 30)),
        ("at noon remind me", "remind", "", at(2026, 12, 23, 12)),
        ("at 12 remind me", "remind", "", at(2026, 12, 23, 12)),
        ("tomorrow at 8 remind me to water the plants", "remind", "water the plants", at(2026, 12, 23, 8)),
        ("remind me at 8 tomorrow to water the plants", "remind", "water the plants", at(2026, 12, 23, 8)),
        ("tomorrow evening at 7 remind me to cook", "remind", "cook", at(2026, 12, 23, 19)),
        ("Can you remind me at 6 pm to call Ana?", "remind", "call Ana", at(2026, 12, 22, 18)),
    ],
)
def test_a_time_said_in_plain_words(text, kind, message, due):
    p = parse(text, at(*NOON))
    assert (p.kind, p.text, p.due, p.repeat) == (kind, message, due, "")


@pytest.mark.parametrize(
    "text, repeat, due",
    [
        ("every weekday at 9 run workflow report", "weekdays", at(2026, 12, 23, 9)),
        ("every day at 15:00 run workflow report", "day", at(2026, 12, 22, 15)),
        ("daily at 9 run workflow report", "day", at(2026, 12, 23, 9)),
        ("every morning at 8 open Mail", "day", at(2026, 12, 23, 8)),
        ("every monday at nine pm open Files", "monday", at(2026, 12, 28, 21)),
        ("every hour remind me to stretch", "hour", at(2026, 12, 22, 15)),
    ],
)
def test_repeats(text, repeat, due):
    p = parse(text, at(*NOON))
    assert (p.repeat, p.due) == (repeat, due)


@pytest.mark.parametrize(
    "text",
    [
        "book a table at 17:30",
        "what happens at 9",
        "at 9, what happens",
        "at 17:30?",
        "open Files in 5 minutes",
        "in 5 minutes of the video, what is said",
        "at 9 the train leaves, book a ticket",
        'type "see you at 5"',
        "set an alarm for 5 pm",
        "remind me to call Ana",
        "remind me to call Ana at 5 about the trip",
        "in 2 hours and 3 weeks remind me",
        "at 25:00 open Files",
        "tell me when the download is done",
        "tell me when the email from Ana arrives",
        "tell me when the spinner is gone",
        "cancel my subscription",
        "every hour of the day has a price",
        "open Files",
    ],
)
def test_a_request_that_only_mentions_a_time_is_an_ordinary_one(text):
    assert parse(text, at(*NOON)) is None


def test_watches_lists_cancels_and_refusals():
    assert parse('tell me when "the download is done" shows up') == Phrase(
        "watch", "the download is done", what="appear"
    )
    assert parse("let me know when Build passed appears.") == Phrase("watch", "Build passed", what="appear")
    assert parse("tell me when Loading is gone") == Phrase("watch", "Loading", what="gone")
    assert parse("tell me when this changes") == Phrase("watch", what="change")
    assert parse("What is scheduled?") == Phrase("list")
    assert parse("show my reminders") == Phrase("list", only_if_any=True)
    assert parse("cancel the reminder") == Phrase("cancel", what="remind")
    assert parse("cancel reminder two") == Phrase("cancel", what="remind", number=2)
    assert parse("cancel all reminders") == Phrase("cancel", what="remind", every=True)
    assert parse("cancel the reminder to call Ana") == Phrase("cancel", "call Ana", what="remind")
    assert parse("stop watching") == Phrase("cancel", what="watch", every=True)
    assert parse("every 5 minutes open Files").kind == "refuse"
    assert parse("remind me every 2 hours to stretch").kind == "refuse"
    assert parse("today at 9am open Files", at(*NOON)).text == "That time has passed today."
    assert parse("remind me in 5 minutes to " + "x" * 2100).kind == "refuse"


@pytest.mark.skipif(sys.platform == "win32", reason="time.tzset is POSIX only")
def test_wall_times_keep_their_hour_across_daylight_saving(monkeypatch):
    monkeypatch.setenv("TZ", "Europe/Berlin")
    time.tzset()
    try:
        day = schedule.next_repeat(datetime(2026, 3, 28, 9), "day", at(2026, 3, 28, 9))
        assert day == datetime(2026, 3, 29, 9) and schedule.stamp(day) - at(2026, 3, 28, 9) == 23 * 3600
        # 02:30 does not exist on 29 March: an hour later that day, 02:30 again the next.
        skipped = schedule.next_repeat(datetime(2026, 3, 28, 2, 30), "day", at(2026, 3, 28, 2, 30))
        assert datetime.fromtimestamp(schedule.stamp(skipped)).hour == 3
        assert schedule.next_repeat(skipped, "day", schedule.stamp(skipped)) == datetime(2026, 3, 30, 2, 30)
        # 02:30 twice on 25 October: once only.
        first = datetime(2026, 10, 25, 2, 30)
        assert schedule.next_repeat(first, "day", schedule.stamp(first)) == datetime(2026, 10, 26, 2, 30)
    finally:
        monkeypatch.undo()
        time.tzset()


# ------------------------------------------------------------------ the scheduler
class Person:
    """The app's session with a scheduler and a fake clock."""

    def __init__(self, tmp_path, *capabilities, clock=None, scheduler=None, **cfg):
        self.clock = clock or FakeClock()
        self.ws = FakeWS()
        self.s = Session(Config(provider="fake", decider="fake", data_dir=str(tmp_path), **cfg), self.ws)
        self.s.owner = True
        self.s.capabilities = set(capabilities)
        self.scheduler = scheduler or Scheduler(str(tmp_path), self.clock)
        self.s.scheduler = self.scheduler

    async def open(self):
        await self.scheduler.attach(self.s)
        # The tests tick by hand.
        await self.scheduler.close()
        self.scheduler.start = lambda: None
        self.frame()
        return self

    def frame(self, color="white"):
        buf = BytesIO()
        Image.new("RGB", (128, 96), color).save(buf, "JPEG")
        self.s.media(HEADER.pack(1, 0.5, self.s.ring.seq + 1) + buf.getvalue())

    async def say(self, text, user=True):
        """One request, to its end; the sentence said back."""
        before = len(self.sent("say"))
        await self.s.start(text, user=user)
        await asyncio.wait_for(self.s.job, 5)
        said = self.sent("say")
        return said[-1]["text"] if len(said) > before else ""

    def sent(self, kind):
        return [e["data"] for e in self.ws.text if e["type"] == kind]

    def bad(self):
        return [(e["type"], errors(e)) for e in self.ws.text if errors(e)]

    async def tick(self):
        await self.scheduler.tick()
        if self.s.job and not self.s.job.done():
            self.frame()  # the client captures once the task is active
            await asyncio.wait_for(self.s.job, 5)

    def saved(self):
        return json.loads((self.scheduler.store.path).read_text())


def run(test):
    asyncio.run(asyncio.wait_for(test(), 20))


def test_a_reminder_is_said_at_its_time_and_is_only_a_message(tmp_path):
    async def test():
        me = await Person(tmp_path).open()
        assert await me.say("remind me in 20 minutes to delete everything") == (
            "I will remind you today at 14:20: delete everything."
        )
        if sys.platform != "win32":
            assert stat.S_IMODE(me.scheduler.store.path.stat().st_mode) == 0o600
        me.clock.sleep(19 * 60)
        await me.tick()
        assert me.sent("say")[-1]["text"].startswith("I will remind you")
        me.clock.sleep(60)
        await me.tick()
        assert me.sent("say")[-1] == {"text": "Reminder: delete everything"}
        assert not me.saved()["entries"] and not me.sent("computer.commands")
        await me.tick()
        assert [d["text"] for d in me.sent("say")].count("Reminder: delete everything") == 1
        assert not me.bad()

    run(test)


def test_in_counts_on_the_monotonic_clock_and_at_on_the_wall_clock(tmp_path):
    async def test():
        me = await Person(tmp_path, "schedule").open()
        await me.say("remind me in 10 minutes to span")
        await me.say("remind me at 18:00 to wall")
        me.clock.t += 4 * 3600  # the clock was set forward
        await me.tick()
        assert [n["text"].split(" (")[0] for n in me.sent("schedule.notice")] == ["Reminder: wall"]
        me.clock.m += 600
        await me.tick()
        assert me.sent("schedule.notice")[-1]["text"] == "Reminder: span"
        assert not me.bad()

    run(test)


def test_a_due_request_goes_the_way_a_typed_one_goes(tmp_path):
    async def test():
        me = await Person(tmp_path, confirmations=True).open()
        await me.say("in 5 minutes press return")
        me.clock.sleep(299)
        await me.tick()
        assert not me.sent("computer.commands")
        me.clock.sleep(1)
        me.s.fresh_after = None
        ticking = asyncio.create_task(me.scheduler.tick())
        async with asyncio.timeout(5):
            while not any(d["title"] == "press return" for d in me.sent("task.updated")):
                await asyncio.sleep(0.01)
        await ticking
        # The task waits for a frame taken now, not one from before.
        assert not me.sent("computer.commands")
        me.frame("black")
        async with asyncio.timeout(5):
            while not me.sent("computer.commands"):
                await asyncio.sleep(0.01)
        line = me.sent("computer.commands")[0]["cmds"][0]
        assert line["line"] == "press return"
        await me.s.receive(
            json.dumps(
                envelope("computer.command.results", {"results": [{"cmd_id": line["cmd_id"], "ok": True, "at": 1.0}]})
            )
        )
        await asyncio.wait_for(me.s.job, 5)
        task = me.sent("task.updated")[-1]
        assert (task["title"], task["state"], task["origin"]) == ("press return", "done", "user")
        assert not me.saved()["entries"] and not me.bad()

    run(test)


def test_a_client_that_schedules_submits_the_due_request_itself(tmp_path):
    async def test():
        me = await Person(tmp_path, "schedule").open()
        await me.say("every hour list workflows")
        me.clock.sleep(3600)
        await me.tick()
        await me.tick()
        assert me.sent("schedule.due") == [{"id": 1, "text": "list workflows"}]
        assert not any(d["title"] == "list workflows" for d in me.sent("task.updated"))
        await me.s.receive(json.dumps(envelope("schedule.set", {"run": 1})))
        me.frame()
        await asyncio.wait_for(me.s.job, 5)
        assert me.sent("say")[-1]["text"] == "No saved workflows yet."
        # It repeats: the next one is an hour on.
        row = me.sent("schedule.list")[-1]["items"][0]
        assert row["due"] == me.clock.t + 3600 and row["when"] == "every hour, next at 16:00"
        # Twice for one offer starts nothing.
        tasks = len(me.sent("task.updated"))
        await me.s.receive(json.dumps(envelope("schedule.set", {"run": 1})))
        assert len(me.sent("task.updated")) == tasks and not me.bad()

    run(test)


def test_a_request_more_than_ten_minutes_late_is_missed_not_run(tmp_path):
    async def test():
        me = await Person(tmp_path, "schedule").open()
        await me.say("at 15:00 open Files")
        await me.say("every day at 15:00 open Notes")
        await me.say("remind me at 15:00 to call Ana")
        await me.scheduler.detach(me.s)
        clock = me.clock
        clock.sleep(3600 + 11 * 60)
        later = await Person(tmp_path, "schedule", clock=clock).open()
        await later.tick()
        notices = {n["id"]: n for n in later.sent("schedule.notice")}
        assert [notices[i]["state"] for i in (1, 2, 3)] == ["missed", "missed", "late"]
        assert "late: it was due 15:00 on 22 December" in notices[3]["text"]
        assert not later.sent("schedule.due")
        [left] = later.saved()["entries"]
        assert left["at"] == "2026-12-23T15:00"
        assert not later.bad()

    run(test)


def test_a_request_a_few_minutes_late_runs_after_a_restart(tmp_path):
    async def test():
        me = await Person(tmp_path, "schedule").open()
        await me.say("in 30 minutes open Files")
        me.clock.sleep(39 * 60)
        later = await Person(tmp_path, "schedule", clock=me.clock).open()
        await later.tick()
        assert later.sent("schedule.due") == [{"id": 1, "text": "open Files"}]
        later.clock.sleep(120)  # the client never submits it: missed after all
        await later.tick()
        assert later.sent("schedule.notice")[-1]["state"] == "missed" and not later.saved()["entries"]

    run(test)


def test_a_busy_session_is_not_interrupted(tmp_path):
    async def test():
        me = await Person(tmp_path).open()
        await me.say("in 1 minute list workflows")
        me.clock.sleep(60)
        me.s.job = asyncio.create_task(asyncio.sleep(60))  # another task
        await me.scheduler.tick()
        assert me.saved()["entries"]
        me.s.job.cancel()
        await asyncio.sleep(0)
        await me.tick()
        assert me.sent("say")[-1]["text"] == "No saved workflows yet."

    run(test)


def test_a_request_that_cannot_start_is_reported(tmp_path, monkeypatch):
    async def test():
        me = await Person(tmp_path).open()
        await me.say("in 1 minute find the invoice")
        me.clock.sleep(60)
        monkeypatch.setattr(me.s, "require_key", lambda spec: (_ for _ in ()).throw(ValueError("no key")))
        await me.tick()
        assert me.sent("say")[-1]["text"] == "Did not run: find the invoice. no key"
        assert not me.saved()["entries"]

    run(test)


def test_list_and_cancel_in_words_and_over_the_protocol(tmp_path):
    async def test():
        me = await Person(tmp_path, "schedule").open()
        assert await me.say("what is scheduled") == "Nothing is scheduled."
        await me.say("remind me in 5 minutes to call Ana")
        await me.say("remind me tomorrow at 8 to water the plants")
        await me.say("every weekday at 9 run workflow report")
        said = await me.say("what is scheduled?")
        assert said.splitlines()[1:] == [
            "1. Reminder: call Ana, today at 14:05.",
            "2. Reminder: water the plants, tomorrow at 08:00.",
            "3. Request: run workflow report, every weekday at 09:00.",
        ]
        assert (await me.say("cancel the reminder")).startswith("Which one?")
        assert await me.say("cancel the reminder to call Ana") == "Cancelled 1. Reminder: call Ana, today at 14:05."
        await me.s.receive(json.dumps(envelope("schedule.set", {"cancel": 3})))
        assert [r["id"] for r in me.sent("schedule.list")[-1]["items"]] == [2]
        await me.s.receive(json.dumps(envelope("schedule.set", {"cancel": "all"})))
        assert me.sent("schedule.list")[-1]["items"] == []
        await me.s.receive(json.dumps(envelope("schedule.set", {})))
        for bad in ({"cancel": "2"}, {"run": "1"}, {"cancel": 1, "run": 1}, {"add": "x"}):
            with pytest.raises(ValueError):
                await me.s.receive(json.dumps({"type": "schedule.set", "data": bad}))
        assert not me.bad()

    run(test)


def test_at_most_twenty(tmp_path):
    async def test():
        me = await Person(tmp_path).open()
        for n in range(MAX_ENTRIES):
            await me.say(f"remind me in {n + 1} minutes to stand")
        assert await me.say("remind me in 1 minute to sit") == ""
        assert me.sent("error")[-1] == {
            "code": "schedule",
            "message": "20 things are scheduled already. Cancel one first.",
        }
        assert len(me.saved()["entries"]) == MAX_ENTRIES

    run(test)


def test_only_the_person_in_the_app_can_schedule(tmp_path, monkeypatch):
    async def test():
        me = await Person(tmp_path).open()
        asked = "remind me in 5 minutes to call Ana"
        planned = []

        async def plan(b, t, routine=None):
            planned.append(t.title)

        monkeypatch.setattr(me.s, "plan", plan)
        # An AI over MCP, a History replay and Live start with user=False: an ordinary request.
        await me.say(asked, user=False)
        await me.s.call("run_task", text=asked)
        await me.s.job
        assert planned == [asked, asked]
        assert not me.scheduler.store.path.exists()
        # A session with no scheduler (not the app's) too, and it has no schedule.set.
        me.s.scheduler = None
        await me.say(asked)
        assert planned[-1] == asked and not me.scheduler.entries
        with pytest.raises(ValueError):
            await me.s.receive(json.dumps(envelope("schedule.set", {})))

    run(test)


def test_the_hub_gives_the_scheduler_to_the_owner_only():
    async def test():
        async with client() as (ws, s):
            assert s.scheduler is not None and s in s.scheduler.sessions
        async with client(owner_token=None) as (ws, s):
            assert s.scheduler is None
            await send(ws, "schedule.set")
            async with asyncio.timeout(3):
                while (event := json.loads(await ws.recv()))["type"] != "error":
                    pass
            assert event["data"]["code"] == "bad_event"
        hub = Hub(Config(provider="fake"), owner_token=APP_OWNER_TOKEN)
        assert not hub.scheduler.sessions

    run(test)


def test_cancelling_nothing_is_an_ordinary_request(tmp_path):
    async def test():
        me = await Person(tmp_path).open()
        for text in ("cancel the reminder", "show my reminders", "stop watching"):
            assert not me.scheduler.takes(me.s, parse(text))

    run(test)


# ------------------------------------------------------------------ watches
async def look(me, after=LOOK_S, color=None, words=None):
    """The next look: the client answers screen.look with a frame of `color`."""
    me.clock.sleep(after)
    asked = len(me.sent("screen.look"))
    await me.scheduler.tick()
    if task := me.scheduler.looks.get(me.s):
        if not task.done():
            async with asyncio.timeout(5):
                while len(me.sent("screen.look")) == asked and not task.done():
                    await asyncio.sleep(0.01)
            me.frame(color or "white")
            if words is not None:
                me.s.elements.receive(
                    {
                        "table": f"t{me.s.ring.seq}",
                        "frame_seq": me.s.ring.seq,
                        "frame": [128, 96],
                        "elements": [{"n": 1, "role": "button", "title": words, "x": 1, "y": 1, "w": 9, "h": 9}],
                    }
                )
        await asyncio.wait_for(task, 5)
    return len(me.sent("screen.look")) - asked


def test_a_watch_for_a_change_takes_one_frame_now_and_then_and_keeps_the_session_free(tmp_path):
    async def test():
        me = await Person(tmp_path, "schedule", "screen.look").open()
        said = await me.say("tell me when this changes")
        assert said.startswith("Watching for a change on the screen.")
        assert not me.s.turn_busy()
        assert await look(me, after=1) == 0  # nothing before the first look is due
        assert await look(me, after=FIRST_LOOK_S) == 1  # the baseline
        assert await look(me, after=1) == 0
        assert await look(me) == 1
        await me.say("list workflows")  # another request runs meanwhile
        assert await look(me, color="black") == 1
        assert me.sent("schedule.notice")[-1] == {
            "id": 1,
            "entry": "watch",
            "state": "seen",
            "text": "The screen changed.",
        }
        assert await look(me) == 0 and not me.saved()["entries"]
        assert not me.bad()

    run(test)


def test_what_the_assistant_did_itself_is_not_news(tmp_path):
    async def test():
        me = await Person(tmp_path, "screen.look").open()
        await me.say("tell me when the screen changes")
        await look(me, after=FIRST_LOOK_S)
        me.s.acted.append((me.s.clock.now(), "click", "click 1 2"))
        await look(me, color="black")
        assert me.scheduler.entries
        await look(me, color="white")
        assert me.sent("say")[-1]["text"] == "The screen changed."

    run(test)


def test_a_watch_for_words_reads_the_screen_as_until_does(tmp_path):
    async def test():
        me = await Person(tmp_path, "screen.look", "ax.elements").open()
        me.s.target_app = "FixtureApp"
        await me.say("tell me when Build passed appears")
        await look(me, after=FIRST_LOOK_S, words="Building")
        assert me.scheduler.entries
        await look(me, words="Build passed")
        assert me.sent("say")[-1]["text"] == '"Build passed" is on the screen.'
        await me.say("tell me when Loading is gone")
        await look(me, after=FIRST_LOOK_S, words="Loading")
        assert me.scheduler.entries
        await look(me, words="Ready")
        assert me.sent("say")[-1]["text"] == '"Loading" is gone from the screen.'
        assert not me.bad()

    run(test)


def test_words_need_readable_text_and_a_watch_needs_a_client_that_can_look(tmp_path):
    async def test():
        me = await Person(tmp_path).open()
        assert not me.scheduler.takes(me.s, parse("tell me when this changes"))
        me.s.capabilities = {"screen.look"}
        assert me.scheduler.takes(me.s, parse("tell me when this changes"))
        assert not me.scheduler.takes(me.s, parse("tell me when Done appears"))
        me.s.mode = "browser"
        assert not me.scheduler.takes(me.s, parse("tell me when this changes"))

    run(test)


@pytest.mark.parametrize(
    "end, why",
    [
        ("time", "2 hours passed"),
        ("nack", "you pressed Stop"),
        ("session", "the session ended"),
        ("restart", "Falling Fast was restarted"),
    ],
)
def test_a_watch_ends_and_says_so(tmp_path, end, why):
    async def test():
        me = await Person(tmp_path, "screen.look").open()
        await me.say("tell me when this changes")
        listener = me
        await look(me, after=FIRST_LOOK_S)
        if end == "time":
            await look(me, after=WATCH_S)
        elif end == "nack":
            await me.s.receive(
                json.dumps(envelope("computer.input.nack", {"scope": "escape", "cmd_ids": [], "released": []}))
            )
            await me.scheduler.deliver()
        elif end == "session":
            await me.scheduler.detach(me.s)
            listener = await Person(tmp_path, clock=me.clock, scheduler=me.scheduler).open()
            await listener.tick()
        else:
            listener = await Person(tmp_path, clock=me.clock).open()
            await listener.tick()
        assert listener.sent("say")[-1]["text"] == f"Stopped watching for a change on the screen: {why}."
        assert not listener.saved()["entries"]

    run(test)


def test_a_watch_is_cancelled_in_words(tmp_path):
    async def test():
        me = await Person(tmp_path, "screen.look").open()
        await me.say("tell me when this changes")
        assert (await me.say("stop watching")).startswith("Cancelled 1. Watching for a change")
        assert await look(me, after=WATCH_S) == 0

    run(test)


# ------------------------------------------------------------------ the file
def test_the_file_is_listed_and_a_damaged_one_is_not_overwritten(tmp_path):
    async def test():
        me = await Person(tmp_path).open()
        await me.say("remind me in 5 minutes to stand")
        assert [(s.name, s.holds) for s in stores(tmp_path)] == [("schedule.json", "1 scheduled")]
        path = me.scheduler.store.path
        path.write_text("{not json")
        later = await Person(tmp_path).open()
        assert await later.say("remind me in 5 minutes to sit") == ""
        assert "Could not read" in later.sent("error")[-1]["message"]
        assert path.read_text() == "{not json"
        assert [s.problem for s in stores(tmp_path)] == ["cannot be read (fix or delete it)"]
        with pytest.raises(ScheduleError):
            later.scheduler.store.load()

    run(test)


@pytest.mark.parametrize(
    "text, due",
    [
        ("remind me at midnight tonight to sleep", at(2026, 12, 23, 0)),
        ("tonight at 12 remind me to sleep", at(2026, 12, 23, 0)),
        ("remind me at 12 at night to sleep", at(2026, 12, 23, 0)),
        ("remind me at 1 tonight to sleep", at(2026, 12, 23, 1)),
        ("at 2 at night remind me", at(2026, 12, 23, 2)),
    ],
)
def test_the_small_hours_of_the_night_are_the_coming_night(text, due):
    p = parse(text, at(*NOON))
    assert (p.kind, p.due) == ("remind", due)


def test_after_midnight_tonight_is_still_this_night():
    assert parse("tonight at 2 remind me", at(2026, 12, 23, 0, 30)).due == at(2026, 12, 23, 2)


def test_a_frames_windows_that_arrive_late_are_not_a_change(tmp_path):
    async def test():
        me = await Person(tmp_path, "schedule", "screen.look").open()

        def meta():
            me.s.ring.newest().meta.update(windows=[[0, 0, 128, 96]], meta_received=True)
            me.s.ring.notify()

        meta()
        await me.say("tell me when this changes")
        for n in range(2):  # the baseline, then the same picture again
            me.clock.sleep(LOOK_S)
            await me.scheduler.tick()
            async with asyncio.timeout(5):
                while len(me.sent("screen.look")) == n:
                    await asyncio.sleep(0.01)
            me.frame()
            asyncio.get_running_loop().call_later(0.05, meta)  # the client sends it after the picture
            await asyncio.wait_for(me.scheduler.looks[me.s], 5)
            await asyncio.sleep(0.1)
        assert me.scheduler.entries and not me.sent("schedule.notice")

    run(test)


def test_a_due_request_goes_to_a_free_client_not_a_busy_one(tmp_path):
    async def test():
        first = await Person(tmp_path, "schedule").open()
        second = Person(tmp_path, "schedule", clock=first.clock, scheduler=first.scheduler)
        await first.scheduler.attach(second.s)
        await first.say("in 1 minute open Files")
        first.clock.sleep(60)
        first.s.job = asyncio.create_task(asyncio.sleep(60))  # the older one is busy
        await first.scheduler.tick()
        assert second.sent("schedule.due") == [{"id": 1, "text": "open Files"}] and not first.sent("schedule.due")
        first.s.job.cancel()

    run(test)


def test_submitting_an_offer_that_cannot_run_says_why(tmp_path):
    async def test():
        me = await Person(tmp_path, "schedule").open()
        await me.say("in 1 minute list workflows")
        me.clock.sleep(60)
        await me.scheduler.tick()
        me.s.job = asyncio.create_task(asyncio.sleep(60))  # something started meanwhile
        await me.s.receive(json.dumps(envelope("schedule.set", {"run": 1})))
        assert me.sent("error")[-1] == {
            "code": "schedule",
            "message": "Busy. The scheduled request starts when this is done.",
        }
        me.s.job.cancel()
        await asyncio.sleep(0)
        await me.scheduler.tick()  # offered again once it is free
        assert len(me.sent("schedule.due")) == 2
        await me.s.receive(json.dumps(envelope("schedule.set", {"cancel": 1})))
        await me.s.receive(json.dumps(envelope("schedule.set", {"run": 1})))
        assert me.sent("error")[-1]["message"] == "That scheduled request was cancelled or is over."
        assert not me.bad()

    run(test)
