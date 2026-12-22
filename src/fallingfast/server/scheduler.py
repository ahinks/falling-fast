"""Runs what schedule.py keeps: reminders, requests due at a time, and watches.

One per brain, for the sessions of the app that started it. No model is called
while anything waits. A due request goes the way a typed one goes, with the
mode and questions of that moment: nothing is approved ahead. A watch asks the
client for one frame now and then (`screen.look`) and reads it as `until` does.
"""

from __future__ import annotations

import asyncio
import sys
import time
from contextlib import suppress
from datetime import datetime
from types import SimpleNamespace

from websockets.exceptions import ConnectionClosed

from ..brain import until
from ..schedule import LATE_S, MAX_ENTRIES, Entry, Phrase, ScheduleError, Store, next_repeat, parse

TICK_S = 1.0
LOOK_S = 15.0  # between two looks while a watch is on
FIRST_LOOK_S = 3.0  # after it was asked: the window the request was typed in has closed
FRAME_S = 5.0  # for the client's frame, then its element table
WATCH_S = 2 * 3600
UNREAD_LOOKS = 4  # looks without readable words before a watch for them gives up
NOTICE_LATE_S = 90  # a reminder this much after its time says so

# CLOCK_BOOTTIME goes on while the computer sleeps, so "in 20 minutes" does too.
_BOOTTIME = getattr(time, "CLOCK_BOOTTIME", None)


class Clock:
    wall = staticmethod(time.time)

    @staticmethod
    def mono() -> float:
        return time.clock_gettime(_BOOTTIME) if _BOOTTIME is not None else time.monotonic()


def _log(line: str) -> None:
    print(f"schedule: {line}", file=sys.stderr, flush=True)


def _short(text: str, limit: int = 120) -> str:
    return text if len(text) <= limit else text[: limit - 1] + "…"


def _watched(entry: Entry) -> str:
    if entry.what == "change":
        return "a change on the screen"
    return f'"{_short(entry.text, 60)}" to {"appear" if entry.what == "appear" else "go away"}'


class Scheduler:
    def __init__(self, data_dir: str, clock=None):
        self.store = Store(data_dir)
        self.clock = clock or Clock()
        self.sessions = []  # the app's connected sessions, oldest first
        self.entries: list[Entry] = []
        self.notices: list[dict] = []  # not yet told to anyone
        self.last = 0  # ids are never given twice
        self.loaded = False
        self.problem = ""
        self.deadline: dict[int, float] = {}  # relative entries: monotonic time they are due
        self.offered: dict[int, object] = {}  # due requests sent to a session that will submit them
        self.watches: dict[int, SimpleNamespace] = {}  # entry id -> session and what it saw
        self.looks: dict[object, asyncio.Task] = {}  # session -> its look in progress
        self.runner: asyncio.Task | None = None
        self.lock = asyncio.Lock()

    # ------------------------------------------------------------- the file
    def load(self) -> None:
        if self.loaded:
            return
        try:
            entries, self.notices, self.last = self.store.load()
        except ScheduleError as exc:
            self.problem = str(exc)
            _log(self.problem)
            return
        self.loaded, self.problem = True, ""
        for e in entries:
            if e.kind == "watch":  # its session ended with the brain that ran it
                self.notice(e, "ended", f"Stopped watching for {_watched(e)}: Falling Fast was restarted.")
            else:
                self.keep(e)

    def keep(self, entry: Entry) -> None:
        self.entries.append(entry)
        if not entry.at and entry.kind != "watch":
            self.deadline[entry.id] = self.clock.mono() + entry.due - self.clock.wall()

    def save(self) -> None:
        try:
            self.store.save(self.entries, self.notices, self.last)
        except ScheduleError as exc:
            _log(str(exc))

    def drop(self, entry: Entry) -> None:
        self.entries.remove(entry)
        self.deadline.pop(entry.id, None)
        self.offered.pop(entry.id, None)
        self.watches.pop(entry.id, None)

    # ------------------------------------------------------------- sessions
    async def attach(self, session) -> None:
        self.load()
        self.sessions.append(session)
        await self.publish(session)
        if self.entries or self.notices:
            self.start()

    async def detach(self, session) -> None:
        if session not in self.sessions:
            return
        self.sessions.remove(session)
        if look := self.looks.pop(session, None):
            look.cancel()
        for ident in [i for i, s in self.offered.items() if s is session]:
            del self.offered[ident]
        await self.end_watches(session, "the session ended")

    async def stopped(self, session) -> None:
        """The person pressed Stop (or Esc twice) in `session`."""
        await self.end_watches(session, "you pressed Stop")

    async def end_watches(self, session, why: str) -> None:
        mine = [e for e in self.entries if e.kind == "watch" and self.watches[e.id].session is session]
        for e in mine:
            self.drop(e)
            self.notice(e, "ended", f"Stopped watching for {_watched(e)}: {why}.")
        if mine:
            self.save()
            await self.changed()

    def start(self) -> None:
        if self.runner is None or self.runner.done():
            self.runner = asyncio.create_task(self.run())

    async def run(self) -> None:
        while self.entries or self.notices:
            try:
                await self.tick()
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # one bad moment must not end every reminder
                _log(f"tick failed: {type(exc).__name__}: {exc}"[:300])
            await asyncio.sleep(TICK_S)

    async def close(self) -> None:
        for task in [self.runner, *self.looks.values()]:
            if task is not None and not task.done():
                task.cancel()
                with suppress(asyncio.CancelledError):
                    await task

    # ------------------------------------------------------------- what is told
    def notice(self, entry: Entry, state: str, text: str) -> None:
        self.notices.append(dict(id=entry.id, entry=entry.kind, state=state, text=text))

    async def deliver(self) -> None:
        while self.notices and self.sessions:
            note = self.notices[0]
            for s in list(self.sessions):
                try:
                    if "schedule" in s.capabilities:
                        await s.emit("schedule.notice", **note)
                    else:
                        await s.emit("say", text=note["text"])
                    break
                except ConnectionClosed:
                    continue
            else:
                return
            self.notices.remove(note)
            self.save()

    def when(self, entry: Entry) -> str:
        if entry.kind == "watch":
            return f"until {datetime.fromtimestamp(entry.ends):%H:%M}"
        due = datetime.fromtimestamp(entry.time())
        if entry.repeat == "hour":
            return f"every hour, next at {due:%H:%M}"
        if entry.repeat:
            days = {"day": "every day", "weekdays": "every weekday"}.get(entry.repeat)
            return f"{days or 'every ' + entry.repeat.title()} at {due:%H:%M}"
        ahead = (due.date() - datetime.fromtimestamp(self.clock.wall()).date()).days
        day = {0: "today", 1: "tomorrow"}.get(ahead, f"on {due:%A} {due.day} {due:%B}")
        return f"{day} at {due:%H:%M}"

    def line(self, entry: Entry) -> str:
        if entry.kind == "watch":
            return f"{entry.id}. Watching for {_watched(entry)}, {self.when(entry)}."
        what = f"Reminder: {entry.text or 'no message'}" if entry.kind == "remind" else f"Request: {entry.text}"
        return f"{entry.id}. {_short(what)}, {self.when(entry)}."

    def rows(self) -> list[dict]:
        return [
            dict(
                id=e.id,
                kind=e.kind,
                text=e.text,
                when=self.when(e),
                due=e.ends if e.kind == "watch" else e.time(),
                repeat=e.repeat,
                **({"what": e.what} if e.what else {}),
            )
            for e in sorted(self.entries, key=lambda e: e.ends if e.kind == "watch" else e.time())
        ]

    async def publish(self, session) -> None:
        if "schedule" in session.capabilities:
            with suppress(ConnectionClosed):
                await session.emit("schedule.list", items=self.rows())

    async def changed(self) -> None:
        for s in list(self.sessions):
            await self.publish(s)

    # ------------------------------------------------------------- the person's words
    def takes(self, session, phrase: Phrase) -> bool:
        """Is this phrase about the schedule here, or an ordinary request?"""
        self.load()
        if phrase.kind == "watch":
            # The client must send a frame when asked; words need what it reads on screen.
            return (
                "screen.look" in session.capabilities
                and session.mode != "browser"
                and (phrase.what == "change" or (session.reads_elements and "ax.elements" in session.capabilities))
            )
        if phrase.kind == "list":
            return not phrase.only_if_any or bool(self.entries)
        if phrase.kind == "cancel":
            return bool(self.named(phrase))
        return True

    def named(self, phrase: Phrase) -> list[Entry]:
        """The entries a cancel means."""
        found = [e for e in self.entries if phrase.what in ("all", e.kind)]
        if phrase.number:
            return [e for e in found if e.id == phrase.number]
        if phrase.text:
            return [e for e in found if phrase.text.casefold() in e.text.casefold()]
        return found

    async def apply(self, session, phrase: Phrase) -> str:
        """Do what the person asked; the sentence to say."""
        self.load()
        if phrase.kind == "refuse":
            raise ScheduleError(phrase.text)
        if self.problem:
            raise ScheduleError(self.problem)
        if phrase.kind == "list":
            if not self.entries:
                return "Nothing is scheduled."
            order = sorted(self.entries, key=lambda e: e.id)
            return "Scheduled:\n" + "\n".join(self.line(e) for e in order)
        if phrase.kind == "cancel":
            found = self.named(phrase)
            if len(found) > 1 and not phrase.every:
                return "Which one? Say cancel and its number, as in cancel reminder 2.\n" + "\n".join(
                    self.line(e) for e in found
                )
            said = [self.line(e) for e in found]
            for e in found:
                self.drop(e)
            self.save()
            await self.changed()
            return "Cancelled " + " ".join(said) if said else "There is nothing like that to cancel."
        if len(self.entries) >= MAX_ENTRIES:
            raise ScheduleError(f"{MAX_ENTRIES} things are scheduled already. Cancel one first.")
        self.last += 1
        now = self.clock.wall()
        if phrase.kind == "watch":
            entry = Entry(self.last, "watch", phrase.text, due=now, what=phrase.what, ends=now + WATCH_S)
            self.watches[entry.id] = SimpleNamespace(
                session=session,
                next=self.clock.mono() + FIRST_LOOK_S,
                ends=self.clock.mono() + WATCH_S,
                change=None,
                acted=None,
                looks=0,
                read=0,
            )
        else:
            entry = Entry(self.last, phrase.kind, phrase.text, due=phrase.due, at=phrase.at, repeat=phrase.repeat)
        self.keep(entry)
        self.save()
        await self.changed()
        self.start()
        if entry.kind == "watch":
            return (
                f"Watching for {_watched(entry)}. I look about every {LOOK_S:.0f} seconds, without a model, "
                f'for up to {WATCH_S // 3600} hours. Say "stop watching" to end it.'
            )
        if entry.kind == "remind":
            return f"I will remind you {self.when(entry)}: {_short(entry.text or 'no message')}."
        return f"Scheduled {self.when(entry)}: {_short(entry.text)}. It asks then as it would now."

    # ------------------------------------------------------------- time
    def late(self, entry: Entry) -> float:
        """Seconds past the entry's time, negative while it is still to come.
        A wall time follows the clock and the time zone; a span does not."""
        if entry.id in self.deadline:
            return self.clock.mono() - self.deadline[entry.id]
        return self.clock.wall() - entry.time()

    def advance(self, entry: Entry) -> None:
        """This run is over: the next one, or the entry goes."""
        self.offered.pop(entry.id, None)
        if not entry.repeat:
            return self.drop(entry)
        now = self.clock.wall()
        if entry.at:
            entry.at = next_repeat(datetime.fromisoformat(entry.at), entry.repeat, now).isoformat(timespec="minutes")
            return
        late = self.late(entry)
        ahead = 3600 - late % 3600
        entry.due = now + ahead
        self.deadline[entry.id] = self.clock.mono() + ahead

    async def tick(self) -> None:
        if not self.sessions:
            return
        async with self.lock:
            touched = False
            for entry in list(self.entries):
                # It can be cancelled while an earlier one is being sent.
                if entry not in self.entries or entry.kind == "watch" or (late := self.late(entry)) < 0:
                    continue
                if entry.kind == "remind":
                    said = f"Reminder: {entry.text}" if entry.text else "This is your reminder."
                    if late > NOTICE_LATE_S:
                        said = f"{said} (late: it was due {self.stamp(entry)})"
                    self.notice(entry, "late" if late > NOTICE_LATE_S else "due", said)
                elif late > LATE_S:
                    self.notice(
                        entry, "missed", f"Missed, and not run: {_short(entry.text)} (due {self.stamp(entry)})."
                    )
                else:
                    await self.submit(entry)
                    continue
                self.advance(entry)
                touched = True
            if touched:
                self.save()
                await self.changed()
            await self.deliver()
        self.watch()

    def stamp(self, entry: Entry) -> str:
        due = datetime.fromtimestamp(self.clock.wall() - self.late(entry))
        return f"{due:%H:%M on} {due.day} {due:%B}"

    async def submit(self, entry: Entry) -> None:
        """A request is due. A client that says `schedule` submits it itself,
        as it does a typed one (it queues it and takes input for it first);
        for any other the brain starts it when a session is free."""
        if entry.id in self.offered:
            return
        clients = [s for s in self.sessions if "schedule" in s.capabilities]
        free = next((s for s in clients or self.sessions if not s.turn_busy()), None)
        if free is None:
            return  # tried again on the next tick
        if not clients:
            return await self.begin(free, entry)
        self.offered[entry.id] = free
        with suppress(ConnectionClosed):
            await free.emit("schedule.due", id=entry.id, text=entry.text)

    async def requested(self, session, ident: int) -> None:
        """schedule.set run: the client submits a due request it was offered."""
        async with self.lock:
            entry = next((e for e in self.entries if e.id == ident and self.offered.get(e.id) is session), None)
            # The client shows it as started: say so when it does not.
            why = "That scheduled request was cancelled or is over." if entry is None else ""
            if entry is not None and session.turn_busy():
                del self.offered[entry.id]  # offered again once it is free
                why = "Busy. The scheduled request starts when this is done."
            if why:
                return await session.emit("error", code="schedule", message=why)
            await self.begin(session, entry)

    async def begin(self, session, entry: Entry) -> None:
        text = entry.text
        self.advance(entry)
        self.save()  # before it starts: a crash in it must not run it again
        await self.changed()
        session.request_pointer = None  # where the pointer was for an earlier request
        before = session.fresh_after
        phrase = parse(text, self.clock.wall())
        if phrase is None or phrase.kind != "watch":  # a watch takes its own looks
            session.fresh_after = session.clock.now()  # not a picture from an earlier task
        try:
            await session.start(text, user=True, scheduled=True)
            await session.publish_tasks()  # the client sends frames while a task is active
        except ConnectionClosed:
            return
        except Exception as exc:  # no key, a mode this session lacks, a full disk
            why = str(exc) or type(exc).__name__
            session.fresh_after = before
            _log(f"entry {entry.id} did not start: {type(exc).__name__}")
            self.notice(entry, "failed", f"Did not run: {_short(text)}. {why}"[:300])
            self.save()

    # ------------------------------------------------------------- watches
    def watch(self) -> None:
        """Start a look in each session whose watches are due one."""
        now = self.clock.mono()
        due: dict[object, list[Entry]] = {}
        for e in self.entries:
            if e.kind != "watch":
                continue
            w = self.watches[e.id]
            if now >= min(w.next, w.ends):
                due.setdefault(w.session, []).append(e)
        for session, entries in due.items():
            if session not in self.looks or self.looks[session].done():
                for e in entries:
                    self.watches[e.id].next = now + LOOK_S  # also when the look fails
                self.looks[session] = asyncio.create_task(self.look(session, entries))

    async def look(self, session, entries: list[Entry]) -> None:
        """One frame for all the watches of `session`, then each reads it."""
        busy = session.turn_busy() or session.guard_tripped() or session.frames_held is not None
        seen = False
        if not busy:
            seq, last = session.ring.seq, session.ring.newest()
            # The client sends what it knows of a picture (its windows) after it: wait for that too.
            told = last is not None and last.meta.get("meta_received")
            with suppress(ConnectionClosed):
                await session.emit("screen.look")
                seen = (
                    await session.ring.wait_for(
                        lambda f: f.seq > seq and (not told or "meta_received" in f.meta), FRAME_S
                    )
                    is not None
                )
            if seen and session.reads_elements:
                await session.elements.wait_for(
                    session.ring.seq, session.ring.newest().width, session.ring.newest().height, FRAME_S
                )
        screen = SimpleNamespace(
            ring=session.ring,
            elements=session.elements if session.reads_elements else None,
            clock=session.clock,
            _turn_mutated=False,
        )
        # What the assistant itself did since the last look is not news.
        acted = tuple(s.acted[-1][0] for s in self.sessions if s.acted)
        ended = []
        async with self.lock:
            for e in entries:
                if e not in self.entries:
                    continue
                w = self.watches[e.id]
                met = False
                if seen:
                    w.looks += 1
                    table = until._table(screen)
                    w.read += table is not None
                    if e.what == "change":
                        if w.change is None or w.acted != acted:
                            w.change, w.acted = until._Change(screen), acted
                        met = w.change()
                    else:
                        met = until._words(screen, e.text, e.what == "gone", 0.0)
                elif busy:
                    w.change = None
                if met:
                    done = {
                        "appear": f'"{_short(e.text, 60)}" is on the screen.',
                        "gone": f'"{_short(e.text, 60)}" is gone from the screen.',
                        "change": "The screen changed.",
                    }[e.what]
                    self.notice(e, "seen", done)
                elif session.guard_tripped():
                    self.notice(e, "ended", f"Stopped watching for {_watched(e)}: screen capture stopped.")
                elif self.clock.mono() >= w.ends:
                    why = "I got no picture of the screen" if not w.looks else f"{WATCH_S // 3600} hours passed"
                    self.notice(e, "ended", f"Stopped watching for {_watched(e)}: {why}.")
                elif e.what != "change" and w.looks >= UNREAD_LOOKS and not w.read:
                    self.notice(e, "ended", f"Stopped watching for {_watched(e)}: words cannot be read on this screen.")
                else:
                    continue
                ended.append(e)
            for e in ended:
                self.drop(e)
            if ended:
                self.save()
                await self.changed()
                await self.deliver()
