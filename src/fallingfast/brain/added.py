"""Words the user adds while a task runs: "use the blue one instead".

The brain that runs the task cuts its turn short and reads them before its
next step. They join the task's own text, so the planner, the check that it is
done and the safety gate all go by the same words.
"""

from __future__ import annotations

from collections.abc import Callable

MAX_CHARS = 2000  # of one addition
MAX_ADDED = 20  # in one task


class CannotAdd(ValueError):
    """The words did not reach the task; the message is for the user."""


class Added:
    def __init__(self) -> None:
        self.new: list[str] = []  # not read yet
        self.count = 0
        self.open = True  # False once the task will read nothing more
        self.wake: Callable[[], None] | None = None

    def put(self, text: str) -> None:
        if not self.open:
            raise CannotAdd("That task had just ended. Ask again as a new request.")
        text = " ".join(text.split())
        if not text or len(text) > MAX_CHARS:
            raise CannotAdd(f"Add 1 to {MAX_CHARS} characters to a running task.")
        if self.count >= MAX_ADDED:
            raise CannotAdd("Too many changes to one task. Stop it and ask again.")
        self.count += 1
        self.new.append(text)
        if self.wake:
            self.wake()

    def join(self, task: str) -> str:
        """`task` with the new words, which then count as read."""
        for text in self.new:
            task += f"\nThe user added while you worked (this goes where the two differ): {text}"
        self.new.clear()
        return task
