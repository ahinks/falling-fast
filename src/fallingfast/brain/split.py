"""One long list, shared out over tabs of the user's browser.

The first tab does a few items and learns how. Then the rest of the list is
handed out in blocks, and two more tabs take blocks too. This file is the list
and its rules, in plain code; server/tabs.py starts and stops the other tabs.

No item is done twice, because code holds the list: a tab opens only items it
was given, and presses or types only on a page no other tab works on.

It stays in one tab when the job does not look like many separate items: a page
that every item went through (a cart), an order that matters, a choice to make
in the list, fewer than `FROM` items left.
"""

from __future__ import annotations

import asyncio
import re
from collections import deque
from dataclasses import dataclass, field
from urllib.parse import urldefrag

from ..commands import MUTATING, Command, command_element, element_name, element_role

FROM = 12  # items left: fewer are done before the other tabs have found their way
BLOCK = 5  # handed out at a time
MOST = 3  # tabs, as in the browser's own panel
LEARNED = 3  # items opened the same way
FAILS = 2  # items a tab could not do, one after the other: it stops, the first tab takes them
_LAST_NUMBER = re.compile(r"\d+(?=\D*$)")
_LOOKS = {"open", "scroll", "copy", "find", "el_focus", "el_scroll"}  # change nothing on a page
# One item may depend on the ones before.
_TOGETHER = re.compile(
    r"\b(until|stop (at|when|if|as|after|once)|as soon as|budget|limit|at most|no more than|up to|(first|last) (\d+|two|three|four|five|ten|few)|half|next free|one (by|after) |"
    r"in (this |that |the |their )?(right |same |given )?(order|sequence)|same (order|cart|basket|form)|cart|basket|"
    r"bis|höchstens|die ersten|die letzten|reihenfolge|nacheinander|warenkorb|"
    r"jusqu\w*|au plus|les premiers|dans l.ordre|panier|hasta|como máximo|los primeros|en orden|carrito|"
    r"fino a|al massimo|i primi|in ordine|carrello|até|no máximo|os primeiros|em ordem|carrinho)\b",
    re.I,
)


def depends(task: str) -> bool:
    # "until 5 pm" and "in total" alike: one tab is never wrong, only slower.
    return bool(_TOGETHER.search(task))


def number(text: str) -> str:
    m = _LAST_NUMBER.search(text)
    return m[0] if m else ""


def page(url: str) -> str:
    return urldefrag(url)[0]


# --------------------------------------------------- how the first tab did it


@dataclass
class Round:
    """One item: opened from a row of a list, done on pages of its own."""

    list: str  # address of the list
    label: str
    row: tuple
    rows: list[tuple[str, tuple]]  # every row there, in order
    urls: set[str] = field(default_factory=set)
    first: str = ""  # the page it opened


@dataclass
class Plan:
    list: str
    now: str  # the item that is open
    rest: list[str]
    urls: tuple[str, str] | None  # what stands before and after an item's number in its address
    pages: frozenset[str] = frozenset()  # of the item that is open
    rows: dict[str, tuple[str, ...]] = field(default_factory=dict)  # what the list said of each


class Trail:
    """What `Repeat` saw, item by item."""

    def __init__(self) -> None:
        self.rounds: list[Round] = []
        self.now: Round | None = None
        self.any = False  # an item was finished: what is opened next is one
        self.acted = False  # typed or pressed something on the pages of the open one
        self.typed: dict[str, str] = {}  # field -> what was typed there last, for the open one

    def at(self, url: str) -> None:
        if self.now is not None and page(url) != self.now.list:
            self.now.first = self.now.first or page(url)
            self.now.urls.add(page(url))

    def finished(self) -> None:
        if self.now is not None and self.any:
            self.rounds = [*self.rounds, self.now][-LEARNED:]
        self.now, self.any, self.acted, self.typed = None, True, False, {}

    def opened(self, view, label: str, row: tuple | None) -> None:
        if self.any and self.now is not None and page(view.url) != self.now.list:
            return  # a link on the item's own page
        self.acted, self.typed = False, {}
        self.now = Round(page(view.url), label, row, view.rows_like(label)) if row else None

    def left(self, view) -> tuple[str, str] | None:
        """(the item that was opened from this list, what its row says now), if something
        was done on its pages and the row has changed since: the site says that it is done."""
        if self.now is None or not self.acted or page(view.url) != self.now.list:
            return None
        rows = [row for label, row in view.rows_like(self.now.label) if label == self.now.label]
        if len(rows) != 1 or len(rows[0]) != len(self.now.row):
            return None
        changed = [new for old, new in zip(self.now.row, rows[0], strict=True) if new != old]
        return (self.now.label, " ".join(changed).strip()) if any(changed) else None

    def lost(self) -> None:
        """Something else happened: these say nothing about the next ones."""
        self.rounds, self.now = [], None

    def plan(self, task: str, some: bool, done) -> Plan | None:
        """How to share out the rest, or None: one tab."""
        rounds = [*self.rounds[-(LEARNED - 1) :], self.now]
        if self.now is None or not self.any or len(rounds) < LEARNED or depends(task):
            return None
        if len({r.list for r in rounds}) > 1 or len({len(r.row) for r in rounds}) > 1:
            return None
        pages = [r.urls for r in rounds[:-1]]
        if not all(pages) or len(set.union(*pages)) < sum(map(len, pages)):
            return None  # nothing of its own, or a page that every item went through
        same = [len(set(cells)) == 1 for cells in zip(*(r.row for r in rounds), strict=True)]
        if some and not all(same):
            return None  # the row says more, and the request may turn on it

        def fits(row: tuple) -> bool:
            return len(row) == len(same) and all(not s or a == b for s, a, b in zip(same, row, self.now.row))

        for r in rounds:
            if next((label for label, row in r.rows if fits(row)), None) != r.label:
                return None  # it picked one further down
        rest = [label for label, row in self.now.rows if fits(row) and label not in done]
        if len(set(rest)) < len(rest) or rest[:1] != [self.now.label] or len(rest) <= FROM:
            return None
        rows = {label: row for label, row in self.now.rows if label in rest}
        return Plan(self.now.list, rest[0], rest[1:], _around(rounds[:-1]), frozenset(self.now.urls), rows)


def _around(rounds: list[Round]) -> tuple[str, str] | None:
    found = set()
    for r in rounds:
        n = number(r.label)
        at = [m for m in re.finditer(r"\d+", r.first) if m[0] == n]
        if not n or len(at) != 1:
            return None
        found.add((r.first[: at[0].start()], r.first[at[0].end() :]))
    return found.pop() if len(found) == 1 else None


# ------------------------------------------------------------------- the list


class Share:
    """The rest of the list, and which tab has what."""

    def __init__(self, plan: Plan) -> None:
        self.list, self.urls, self.rows = plan.list, plan.urls, plan.rows
        self.order = {label: i for i, label in enumerate([plan.now, *plan.rest])}
        self.numbers = {number(label): label for label in self.order}
        if len(self.numbers) < len(self.order) or "" in self.numbers:
            self.numbers = {}  # names tell them apart, numbers do not
        self.free = deque(plan.rest)
        self.mine: dict[int, list[str]] = {}  # tab -> its items, the open one first
        self.open: dict[int, str] = {1: plan.now}
        self.pages = dict.fromkeys(plan.pages, 1)  # address -> the only tab that works there
        self.by_others: list[str] = []
        self.half: list[str] = []  # open in a tab that stopped
        self.changed = asyncio.Event()
        self.asking = asyncio.Lock()  # one question to the user at a time
        self.mine[1] = [plan.now]
        self.lead = Seat(self, 1)

    def seat(self) -> Seat:
        tab = max(self.mine) + 1
        self.mine[tab] = []
        return Seat(self, tab)

    def label(self, text: str) -> str:
        """The item that a link, an address or the model means, or ""."""
        if text in self.order:
            return text
        if "://" in text:
            if self.urls is None:
                return ""
            pre, post = self.urls
            text = page(text)
            if not (text.startswith(pre) and text.endswith(post)):
                return ""
            text = text[len(pre) : len(text) - len(post)] if post else text[len(pre) :]
            return self.numbers.get(text, "")
        return ""

    def address(self, label: str) -> str:
        """Where an item is, for a list too long to show its link, or ""."""
        url = number(label).join(self.urls) if self.urls else ""
        return url if url and self.label(url) == label else ""

    def take(self, tab: int) -> None:
        """Its next block, before it runs out: it opens the next as it finishes one."""
        has = self.mine.get(tab)
        if has is not None and len(has) < 2 and self.free:
            size = max(1, min(BLOCK, -(-len(self.free) // len(self.mine))))
            has += [self.free.popleft() for _ in range(size)]

    def untouched(self, view, done) -> list[str]:
        """Items in `done` whose row says what it said before anybody opened them, on a
        list where the rows of finished items change: they are not finished."""
        now = {label: row for label, row in view.rows_like(next(iter(self.order))) if label in self.rows}
        same = {label: now[label] == self.rows[label] for label in done if label in now}
        return [label for label, s in same.items() if s] if list(same.values()).count(False) >= LEARNED else []

    def is_finished(self, label: str) -> bool:
        return label not in self.free and not any(label in has for has in self.mine.values())

    def finished(self, tab: int, label: str) -> None:
        if label in self.mine.get(tab, ()):
            self.mine[tab].remove(label)
            if tab != 1:
                self.by_others.append(label)
        if self.open.get(tab) == label:
            del self.open[tab]
        self.changed.set()

    def leave(self, tab: int) -> None:
        """This tab does no more. What it had goes to the others; what it had open, to the first."""
        left, half = self.mine.pop(tab, []), self.open.pop(tab, None)
        if half in left:
            left.remove(half)
            self.half.append(half)
            self.mine[1].append(half)
        self.free.extendleft(reversed(left))
        self.pages = {url: 1 if t == tab else t for url, t in self.pages.items()}
        self.changed.set()

    @property
    def alone(self) -> bool:
        return list(self.mine) == [1]


class Seat:
    """One tab's place at the list, for its brain."""

    def __init__(self, share: Share, tab: int) -> None:
        self.share, self.tab, self.leads = share, tab, tab == 1
        self.fails = 0
        self.count = None  # the session's: how many steps of this tab needed no model
        self.disband = None  # the session's: stops the other tabs, returns what they had open

    @property
    def now(self) -> str:
        return self.share.open.get(self.tab, "")

    @property
    def waits(self) -> bool:
        return self.leads and self.over and not self.share.alone

    @property
    def items(self) -> list[str]:
        self.share.take(self.tab)
        return self.share.mine.get(self.tab, [])

    def next(self) -> str:
        return next((label for label in self.items if label != self.now), "")

    @property
    def over(self) -> bool:
        return not self.items

    def _open(self, label: str, view) -> str:
        """How to open it. A row out of view has no number to press."""
        url = ""
        if view is not None and page(view.url) == self.share.list:
            if not any(c.role == "link" and c.name == label for c in view.controls):
                url = self.share.address(label)
        return f'open {label}. Its row is out of view, so write: open "{url}".' if url else f"open {label}."

    def hint(self, view=None) -> str:
        if self.share.alone and not self.share.free and self.over:
            return ""
        # A small model that read "Yours: 5, 6 (open now: 4)" on the page of 4 took 4 for another tab's, and left it.
        now, after = self.now, [x for x in self.items if x != self.now]
        said = f"The list is shared with other tabs that work at the same time. Yours: {', '.join([now, *after] if now else after) or 'no more'}. "
        line = f'finish it and write its line, item "{now}" done or failed "why"'
        if now and after:
            return f"{said}First {now}, which you opened: {line}. Then {self._open(after[0], view)} Open no others."
        if after:
            return f"{said}Now {self._open(after[0], view)} The list is at {self.share.list}. Open no others."
        said += f"You opened {now}: {line}. " if now else ""
        return said + "Then nothing is left for you: do not open another, do not write done."

    def refuses(self, cmd: Command, url: str) -> str:
        """Why this line may not run, or "". It also makes a page this tab's own."""
        share = self.share
        if target := self._opens(cmd):
            if target not in self.items:
                return f"{target} is not yours: another tab does it, or it is done. {self.hint()}"
            if self.now in self.items and target != self.now:
                return f"{self.now} is not finished, so {target} was not opened. {self.hint()}"
            return ""
        if cmd.verb not in MUTATING or cmd.verb in _LOOKS:
            return ""
        here = page(url)
        if not here or here == share.list:
            return ""
        label = share.label(here)
        if label and label not in self.items:
            return f"This page is {label}, which is not yours. {self.hint()}"
        if share.pages.setdefault(here, self.tab) != self.tab:
            return f"Another tab works on this page. {self.hint()}"
        return ""

    def _opens(self, cmd: Command) -> str:
        if cmd.verb == "open":
            return self.share.label(cmd.args.get("text", ""))
        el = command_element(cmd)
        if cmd.verb == "el_press" and el is not None and element_role(el) == "link":
            return self.share.label(element_name(el))
        return ""

    def ran(self, cmd: Command) -> None:
        """This line ran."""
        if target := self._opens(cmd):
            self.share.open[self.tab] = target
        elif cmd.verb == "item":
            named = self.share.label(cmd.args["name"])
            label = named or self.now  # the model may name it in words of its own
            self.fails = 0 if cmd.args["done"] else self.fails + 1
            if label in self.items:
                self.share.finished(self.tab, label)

    def claims(self, cmd: Command) -> bool:
        """This line says that the open item is done."""
        return bool(
            cmd.args["done"] and self.now in self.items and self.share.label(cmd.args["name"]) in ("", self.now)
        )

    def miscounts(self, cmd: Command) -> str:
        """Why this item line does not count, or "": another tab does that one, or nobody yet."""
        named = self.share.label(cmd.args["name"])
        if named and named not in self.items and not self.share.is_finished(named):
            return f"{named} is not yours, so that line was not counted. {self.hint()}"
        return ""

    @property
    def gives_up(self) -> bool:
        return not self.leads and self.fails >= FAILS

    async def turn(self, stopping) -> str:
        """Before a turn. "": go on. "end": this tab has nothing left.
        For the first tab, which waits for the others: what the model has to know."""
        if not self.leads:
            return "end" if self.over or self.gives_up else ""
        while self.waits and not stopping():
            self.share.changed.clear()
            try:
                async with asyncio.timeout(0.5):  # a stop comes from elsewhere
                    await self.share.changed.wait()
            except TimeoutError:
                pass
        if self.share.half and self.items:
            half, self.share.half = self.share.half, []
            return (
                f"Another tab stopped while it had {', '.join(half)} open. It may be half done: look at it before you "
                "do anything there. It is yours now."
            )
        if self.over and self.share.alone:
            n = len(self.share.by_others)
            return "end" + (
                f"All {len(self.share.order)} items that were shared out are finished, {n} of them in other tabs. "
                "Do what is left of the task."
                if n
                else ""
            )
        return ""
