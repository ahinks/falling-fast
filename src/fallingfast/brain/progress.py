"""Does a long job get anywhere? The task's limits count from its last progress.

A task may take `max_turns` turns and `max_seconds` seconds. Each turn that acts
and leads to a screen this task has not seen before starts both counts again, up
to `job_turns` and `job_seconds` in all: 60 orders take as long as they need, and
a task that goes round in circles ends as early as it always did.
"""

from __future__ import annotations

import asyncio
import hashlib

from .until import _CLOCK, TIME_LIMIT, _table, _texts


class Progress:
    """One run's limits. `last_turn` is the turn it must finish by."""

    def __init__(self, brain) -> None:
        self.brain, cfg = brain, brain.cfg
        self.turns, self.seconds = cfg.max_turns, cfg.max_seconds
        self.job_turns = max(cfg.job_turns, self.turns)
        self.job_seconds = max(cfg.job_seconds, self.seconds)
        self.long = self.job_turns > self.turns or self.job_seconds > self.seconds
        self.last_turn = self.turns
        self.since = 0.0  # working seconds at the last progress
        self._judged = 0
        self._changes = None
        self._seen: set[str] = set()

    @property
    def shown_limit(self) -> int:
        """The limit the model is told: "turn 9 of 10" made it hurry through a long list."""
        return max(self.last_turn, self.job_turns) if self.long else self.last_turn

    def begin(self, turn: int) -> None:
        """A model starts, or another takes over: it gets turns of its own."""
        self.job_turns = max(self.job_turns, turn + self.turns)
        self.last_turn = turn + self.turns
        self._judged = turn
        self._changes = getattr(self.brain.ring, "changes", None)

    def after(self, turn: int, worked: float) -> None:
        """After turn `turn`; `worked`: seconds spent so far, waits left out."""
        if not self.long or turn <= self._judged:
            return
        self._judged = turn
        changes, before = getattr(self.brain.ring, "changes", None), self._changes
        self._changes = changes
        if not self.brain._turn_actions:
            return
        moved = changes != before
        state = self._state(moved)
        if state is None or state in self._seen:
            return
        self._seen.add(state)
        self.last_turn = max(self.last_turn, min(self.job_turns, turn + self.turns))
        self.since = worked
        limit = TIME_LIMIT.get()
        if limit is not None and not limit.expired() and limit.when() is not None:
            left = min(self.seconds, self.job_seconds - worked)
            limit.reschedule(max(limit.when(), asyncio.get_running_loop().time() + left))

    def out_of_time(self, worked: float) -> bool:
        return worked > self.job_seconds or worked - self.since > self.seconds

    def why(self, turn: int, worked: float) -> str:
        """Why the limits ended a long job, in words for the user."""
        if not self.long:
            return ""
        turns, seconds = turn >= self.job_turns, worked > self.job_seconds
        if turns and self.job_turns == self.turns or seconds and self.job_seconds == self.seconds:
            return "that is the limit in your own settings"
        if turns or seconds:
            return f"it reached the longest a job may take ({self.job_seconds / 60:g} minutes, see Settings)"
        return "it was not getting any further"

    def _state(self, moved: bool) -> str | None:
        """What the screen says now, clocks left out; without a list of
        controls, what was just done, when the picture changed."""
        table = _table(self.brain)
        if table is not None:
            url = table.page.url if table.page is not None else ""
            said = [url, *(_CLOCK.sub("", t) for t in _texts(table))]
        elif moved:
            said = self.brain._turn_actions
        else:
            return None
        return hashlib.sha256("\n".join(said).encode("utf-8", "replace")).hexdigest()
