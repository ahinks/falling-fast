"""A request the user made in the app, done by a helper in their browser.

The app's session (mode `browser`) keeps a task of its own and follows the
helper's: what it says and asks, how it ends and what it used. The app then
needs nothing new for its cards, approvals, stop, queue and usage. Nothing of
the screen is captured for it.
"""

from __future__ import annotations

import asyncio
from contextlib import suppress

from websockets.exceptions import ConnectionClosed

from ..brain import items
from .dispatch import MissingKey

ONLY_THE_USER = (
    "the Falling Fast app is set to Browser, for the user's own requests. Use place='browser' to hand the browser a "
    "task, or ask the user to pick another mode for the screen"
)
CLOSED = "Your browser closed, so the task stopped."
STOPPED = "Stopped in the browser."
FOLLOWED = {"say", "error", "confirm.request", "confirm.closed"}
OWN_ERRORS = {"bad_event", "learned"}  # about the browser panel itself, not the task


async def follow(helper, kind, data) -> None:
    """Pass on what `helper` sends its browser, to the app that asked for the task."""
    if helper.part_of is not None and not kind.startswith("confirm."):
        return  # another tab of the same job: only its questions are news
    if kind in FOLLOWED and not (kind == "error" and data.get("code") in OWN_ERRORS):
        with suppress(ConnectionClosed):  # the app is going: its session stops the task
            await helper.follower.emit(kind, **data)


async def run(s, t, spoken=None) -> None:
    """The job of session `s` for its task `t`."""
    helper = theirs = None
    try:
        await s.publish_tasks()
        await s.label("Thinking")
        helper = await s.lend(s, t.title)
        s.helper, helper.follower = helper, s
        s.declined = helper.declined  # a No in the app holds for the helper that would offer again
        before = helper.unfinished = s.unfinished or helper.unfinished
        theirs = (await helper.start(t.title, user=True, spoken=spoken))["task_id"]
        s.runs[t.id] = helper.runs[theirs]
        early, s.added = s.added.new, helper.added  # None: no model, so nothing reads more words
        if s.added is not None:
            for text in early:  # added before the browser had the task
                s.added.put(text)
        elif early:
            await s.emit("error", code="cannot_add", message="That needed no model. Ask again as a new request.")
        await asyncio.wait([helper.job])
        while helper.stopping:  # its own stop says so only at the end
            await asyncio.sleep(0.01)
        await finish(s, t, helper, theirs, before)
    except asyncio.CancelledError:
        await s._cancelled_job(t)
        raise
    except MissingKey as exc:
        await failed(s, t, "missing_key", str(exc))
    except ValueError as exc:
        await failed(s, t, "browser", str(exc))
    except Exception as exc:
        await s.task_crashed(t, exc)
    finally:
        if helper is not None:
            helper.follower = None
            if theirs is not None and helper.current == theirs:
                await helper.stop()
            if theirs is not None:
                s.unfinished = helper.unfinished  # also after a stop: "go on" takes it up
    s.tasks.done(t.id)
    s.end_run(t.id)
    s.current = None
    await s.publish_tasks()
    await s.label("Listening")


async def finish(s, t, helper, theirs, before) -> None:
    """How the helper's task ended is how this one does."""
    kept = helper.unfinished if helper.unfinished is not before else None  # not an older job's
    left = f" {kept.items.told()} {items.SAY_GO_ON}" if kept else ""
    if helper.closed:
        return await failed(s, t, "browser", CLOSED + left)
    notes = helper.tasks.notes(theirs)
    if theirs in helper.stopped and not notes:
        return await failed(s, t, "browser", STOPPED + left)
    for note in notes[-1:]:
        s.tasks.note(note, t.id)
    for ours, those in ((s.stopped, helper.stopped), (s.asked, helper.asked)):
        if theirs in those:
            ours.add(t.id)
    for ours, those in ((s.replays, helper.replays), (s.offers, helper.offers), (s.verdicts, helper.verdicts)):
        if theirs in those:
            ours[t.id] = those[theirs]


async def failed(s, t, code, message) -> None:
    s.stopped.add(t.id)
    s.tasks.note(message, t.id)
    await s.emit("error", code=code, message=message)
