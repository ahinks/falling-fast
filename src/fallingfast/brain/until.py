"""`until`: the brain waits for the screen itself, with no model call.

    until "words" SECONDS        until those words are on the screen
    until gone "words" SECONDS   until they are no longer there
    until change SECONDS         until the picture or page text changes

It reads what already arrives while a task runs: frames, the element table and
a web page's text. Nothing is sent to the client. When the wait ends, the rest
of the reply runs only as far as it still fits the screen (`skips`).
"""

from __future__ import annotations

import asyncio
import re
from contextvars import ContextVar
from io import BytesIO

from PIL import Image

from .. import draw
from ..capture.gate import ChangeGate, diff_score, thumbnail
from ..commands import COORD_VERBS, ELEMENT_REF_VERBS, Command

MAX_PER_TASK = 6
# The longest wait in a task that asks for none. A small model wrote `until
# change 600` on a page that had long finished, and the task stood still for
# ten minutes.
UNASKED_S = 20
_ASKED = re.compile(
    r"\b(wait|until|till|as soon as|once|watch|monitor|notify|let me know|tell me when|finish\w*|complet\w*|"
    r"countdown|minutes?|seconds?|hours?|when (it|its|the|my|this|that|there)\b(?! was))\b",
    re.I,
)
POLL_S = 0.1
UNREADABLE = "the words cannot be read here, use until change SECONDS"
# The capture's own idea of a change: a caret or a clock stays well under it.
CHANGE_SCORE = ChangeGate().threshold
TEXT_KEYS = ("title", "label", "value", "placeholder", "dialog")
_CLOCK = re.compile(r"\d{1,2}:\d{2}(?::\d{2})?")
# Lines that point at something seen in the picture or table of the turn.
AIMED = COORD_VERBS | ELEMENT_REF_VERBS | (draw.ALL_DRAW_VERBS - {"clear", "erase", "answer"})

# The running task's asyncio time limit (server/session.py), moved on by the
# time spent waiting here.
TIME_LIMIT: ContextVar[asyncio.Timeout | None] = ContextVar("until_time_limit", default=None)


class Until:
    """One run's waits."""

    def __init__(self) -> None:
        self.count = 0  # `until` lines this task
        self.waited = 0.0  # seconds they took: not part of max_seconds
        self.halt: str | None = None  # this turn's later lines: "all" skipped, or "aimed" ones on
        self.active = False  # waiting now: a changing screen is expected
        self.seen = None  # the frame the last wait ended on, for the stale plan check


def _norm(text: str) -> str:
    return " ".join(text.split()).casefold()


def _table(brain):
    """The newest table when it can be read, else None: picture only."""
    t = brain.elements.latest if brain.elements is not None else None
    return t if t is not None and (t.page is not None or t.elements) else None


def _texts(table) -> list[str]:
    out = [
        _norm(el[k])
        for el in table.elements.values()
        if el.get("role") != "browsertab"  # another tab's title is not on this page
        for k in TEXT_KEYS
        if el.get(k)
    ]
    if table.page is not None:
        out += [_norm(s) for s in (table.page.title, table.page.text) if s]
    return out


def _page(brain):
    """The web page's text without clock times, or None."""
    t = _table(brain)
    page = t.page if t is not None else None
    return None if page is None else (page.url, page.title, _norm(_CLOCK.sub("", page.text)))


def _thumb(frame):
    try:
        with Image.open(BytesIO(frame.jpeg)) as im:
            return thumbnail(im)
    except (OSError, ValueError):
        return None


class _Change:
    """Has the screen changed noticeably since this was made?"""

    def __init__(self, brain) -> None:
        self.brain = brain
        self.frame = self.thumb = self.page = None
        self.seq = -1

    def __call__(self) -> bool:
        f = self.brain.ring.newest()
        page = _page(self.brain)
        if self.page is None:
            self.page = page
        elif page is not None and page != self.page:
            return True
        if f is None or f.seq == self.seq:
            return False
        # A client sends what it knows of a picture (its windows) after it: until
        # then only the pixels count, and this picture is looked at again.
        told = "meta_received" in f.meta
        base = self.frame
        if told or base is None or "meta_received" not in base.meta:
            self.seq = f.seq
        if base is None:
            self.frame, self.thumb = f, _thumb(f)
            return False
        if (f.width, f.height) != (base.width, base.height):
            return True
        if told == ("meta_received" in base.meta) and f.meta.get("windows") != base.meta.get("windows"):
            return True
        if self.thumb is None or f.jpeg == base.jpeg or (now := _thumb(f)) is None:
            return False
        return diff_score(self.thumb, now) >= CHANGE_SCORE


def _words(brain, words: str, gone: bool, start: float) -> bool:
    table = _table(brain)
    if table is None:
        return False
    if gone and brain._turn_mutated:
        # Let the action just before show first: the old table may not have
        # the words it is about to bring up.
        if brain._moved_since_mutation(brain._last_posted_client_t):
            if brain._seq_at_mutation is not None and table.frame_seq <= brain._seq_at_mutation:
                return False
        elif brain.clock.now() - start < brain.cfg.app_response_timeout_s:
            return False
    texts = _texts(table)
    if not texts:
        return False  # a blank moment while a page loads says nothing
    there = any(_norm(words) in t for t in texts)
    return not there if gone else there


def _done(brain, timing, note: str) -> None:
    timing.dispatched_t = brain.clock.now()
    brain.confirmed.append(f"{timing.command} ({note})")
    brain.print(f"  {timing.command}: {note}")
    brain._finish_timing(timing)


def skips(brain, cmd: Command, timing, assessment: asyncio.Task | None) -> bool:
    """True: an earlier `until` of this reply leaves this line out."""
    state = brain.until
    if state.halt is None or brain._lets_go(cmd):
        return False
    mouse = cmd.verb in ("hold", "release") and cmd.args.get("key") == "mouse"
    if state.halt == "aimed":
        if not (cmd.verb in AIMED or mouse):
            return False
        state.halt = "all"  # what follows a skipped line was written for it
        brain.feedback.append(
            f"{cmd.as_written} and the lines after it did not run: they were written for the screen before the "
            "wait. Look at it now."
        )
    brain._not_run(cmd)
    if assessment is not None:
        assessment.cancel()
    if mouse and cmd.verb == "hold":
        brain._hold_points.pop(id(cmd), None)
        brain._planned_held.discard("mouse")
    timing.extra["verdict"] = "deny"
    timing.extra["soft"] = True
    timing.dispatched_t = brain.clock.now()
    brain.confirmed.append(f"{cmd.as_written} (skipped: after until)")
    brain._finish_timing(timing)
    return True


def _fail(brain, timing, why: str) -> None:
    brain.until.halt = "all"
    brain.feedback.append(f"{timing.command} did not run: {why}. The lines after it did not run.")
    timing.extra["error"] = why
    _done(brain, timing, f"not run: {why}")


async def wait(brain, cmd: Command, timing) -> None:
    """Run one `until` line."""
    state = brain.until
    timing.command = cmd.as_written
    timing.extra["verdict"] = "allow"
    if brain.cfg.dry_run:
        return _done(brain, timing, "ok, simulated")
    # A replay has no such wait: a task that needed one is not offered for keeping.
    if (recording := getattr(brain, "recording", None)) is not None:
        recording.usable = recording.eligible = False
    what, words, seconds = cmd.args["what"], cmd.args["words"], cmd.args["s"]
    if state.count >= MAX_PER_TASK:
        return _fail(brain, timing, f"at most {MAX_PER_TASK} until lines in one task")
    if what != "change" and _table(brain) is None:
        return _fail(brain, timing, UNREADABLE)
    state.count += 1
    asked = _ASKED.search(" ".join([brain.task, *brain.transcript]))
    if capped := seconds > UNASKED_S and not asked:
        seconds = UNASKED_S
    changed = _Change(brain)
    loop = asyncio.get_running_loop()
    limit, began = TIME_LIMIT.get(), loop.time()
    due = None if limit is None or limit.expired() else limit.when()
    if due is not None:
        limit.reschedule(due + seconds + 1)
    start = brain.clock.now()
    slept = met = stopped = False
    state.active = True
    try:
        while not (stopped := brain._stopping() or bool(brain.added.new)):
            if not brain._frames_held_now():
                met = changed() if what == "change" else _words(brain, words, what == "gone", start)
            if met or brain.clock.now() - start >= seconds:
                break
            slept = True
            try:
                async with asyncio.timeout(min(POLL_S, max(0.0, start + seconds - brain.clock.now()))):
                    await brain.interrupted.wait()
            except TimeoutError:
                pass
    finally:
        state.active = False
        state.seen = brain.ring.newest()
        took = brain.clock.now() - start
        state.waited += took
        if due is not None and not limit.expired():
            limit.reschedule(due + loop.time() - began)
    brain._log("until", line=cmd.raw, met=met, stopped=stopped, seconds=round(took, 2))
    if stopped:
        timing.extra["skipped"] = "interrupted"
        return _done(brain, timing, "skipped: interrupted")
    if not met:
        state.halt = "all"
        brain.feedback.append(
            f"{cmd.as_written} timed out after {seconds:g} s. The lines after it did not run."
            + (" The task does not ask to wait: go on with what is there now." if capped else "")
        )
        return _done(brain, timing, f"timed out after {seconds:g} s")
    if slept:
        state.halt = "aimed"
    _done(brain, timing, f"ok, after {took:.0f} s")
