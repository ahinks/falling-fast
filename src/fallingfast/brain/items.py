"""The items of a long job that are finished.

    item "Order 12" done "AB12"
    item "Order 13" failed "sold out"

The model sees its last 12 commands, so after 40 orders it cannot know which are
booked. This list stays in every prompt, short, and outlives the task: a job that
stopped goes on from it when the user says so.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field

from .repeat import Repeat, mask

FROM_TURN = 6  # a task that ends before needs no list
MAX_ITEMS = 2000
SHOWN_CHARS = 1500
TOLD_CHARS = 4000
HINT = (
    "If this task is a list of separate items, write a line the moment one is finished: "
    'item "NAME" done, or item "NAME" failed "why". Add what the user needs back from it: '
    'item "NAME" done "RESULT". The list stays with you, so nothing is done twice.'
)
GO_ON = (
    "This job stopped before it was finished. Go on with what is left. Look first: the item after the last "
    "finished one may be half done, or done and not in the list."
)
SAY_GO_ON = 'Say "go on" to do the rest.'
_NUMBERED = re.compile(r"(.*?)(\d{1,9})")
_GO_ON = re.compile(
    r"(?:please\s+)?(?:go on|carry on|keep going|continue|resume)(?:\s+(?:with\s+)?(?:it|that|the (?:job|task|rest)|where you (?:left off|stopped)))?"
    r"(?:\s+please)?|(?:bitte\s+)?(?:mach weiter|weiter)|continue[rz]?|contin[uú]a|sigue",
    re.I,
)


def go_on(text: str) -> bool:
    return bool(_GO_ON.fullmatch(text.strip().strip(".!,")))


def _names(keys: list[str], room: int) -> str:
    """`Order 1 to 37, "Lamp"`: numbers in a row as one, the newest that fit."""
    parts: list[tuple[str, int, int] | str] = []
    for key in keys:
        m = _NUMBERED.fullmatch(key)
        last = parts[-1] if parts else None
        if m and isinstance(last, tuple) and last[0] == m[1] and int(m[2]) == last[2] + 1:
            parts[-1] = (last[0], last[1], int(m[2]))
        else:
            parts.append((m[1], int(m[2]), int(m[2])) if m and not m[2].startswith("0") else key)
    out: list[str] = []
    for i, part in enumerate(reversed(parts)):
        said = (
            part if isinstance(part, str) else f"{part[0]}{part[1]}" + (f" to {part[2]}" if part[2] > part[1] else "")
        )
        room -= len(said) + 2
        if room < 0 and out:
            out.append(f"{len(parts) - i} more before these")
            break
        out.append(said)
    return ", ".join(reversed(out))


class Unsaid:
    """Pages left without a line about them: the model went from order/1 straight to order/2.
    Nothing is learned that way, nothing can be shared out, and it never saw that the
    first one was finished. It is told so, at most `TIMES` times in a job."""

    TIMES = 4

    def __init__(self) -> None:
        self.url, self.title, self.count, self.left, self.told = "", "", 0, "", 0

    def at(self, url: str, title: str, count: int) -> None:
        """A turn starts on this page, with `count` items written down."""
        if url == self.url:
            return
        next_one = bool(self.url) and re.search(r"\d", url) and mask(url) == mask(self.url)
        self.left = self.title if next_one and count == self.count and self.told < self.TIMES else ""
        self.told += bool(self.left)
        self.url, self.title, self.count = url, title or url, count

    def for_model(self) -> str:
        if not self.left:
            return ""
        return (
            f'You went from the page "{self.left}" to the next one and wrote no item line for it. If that was an item of '
            'this task and it is finished, write its line now: item "NAME" done. After this one, open the page with the '
            "list again: there you see that it is finished, and open the next one from there."
        )


@dataclass
class Items:
    """What is finished: name -> (done, result), in the order it was."""

    seen: dict[str, tuple[bool, str]] = field(default_factory=dict)
    repeat: Repeat = field(default_factory=Repeat, repr=False, compare=False)  # the steps they share

    def __bool__(self) -> bool:
        return bool(self.seen)

    def add(self, name: str, done: bool, result: str) -> str:
        """Why the model should look again, or ""."""
        before = self.seen.pop(name, None)
        if before is None and len(self.seen) >= MAX_ITEMS:
            return f"the list is full ({MAX_ITEMS} items)"
        self.seen[name] = (done, result)
        if before and before[0] and done:
            return f'item "{name}" was finished before. Make sure that it was not done twice, and go on with one that is not in the list'
        return ""

    @property
    def done(self) -> list[str]:
        return [k for k, (ok, _) in self.seen.items() if ok]

    @property
    def failed(self) -> list[str]:
        return [k for k, (ok, _) in self.seen.items() if not ok]

    def for_model(self) -> str:
        if not self.seen:
            return ""
        out = f"Finished items ({len(self.done)}), never do these again: {_names(self.done, SHOWN_CHARS) or 'none'}"
        if self.failed:
            out += f". Failed ({len(self.failed)}): {_names(self.failed, SHOWN_CHARS // 3)}"
        return out

    def count(self) -> str:
        n, bad = len(self.done), len(self.failed)
        return f"{n} item{'' if n == 1 else 's'} done" + (f", {bad} failed" if bad else "")

    def told(self) -> str:
        """For the user and the AI that asked: how far it got."""
        if not self.seen:
            return ""
        last = f". Last: {self.done[-1]}" if self.done else ""
        return self.count() + last + "."

    def results(self) -> str:
        """What the items gave back, one a line; "" when none gave anything."""
        lines = [f"{k}: {'' if ok else 'failed. '}{r}".rstrip() for k, (ok, r) in self.seen.items() if r or not ok]
        text = "\n".join(lines)
        return text if len(text) <= TOLD_CHARS else text[:TOLD_CHARS].rsplit("\n", 1)[0] + "\n(more left out)"


@dataclass
class Unfinished:
    """A job that stopped, for "go on" in the same session. Never written to disk."""

    text: str
    items: Items
    user: bool  # asked by the person; another AI's job goes on only for that AI
