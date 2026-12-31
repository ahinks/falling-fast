"""Steps a long job repeats for every item, done without asking the model.

Of 206 requests for 60 orders, 121 copied a code from one line into one field, or
opened the next order. After the model did such a page the same way three times,
this does it, as the lines the model would have written: they go through the same
parser, safety gate and checks as the model's own.

How it learns: every text in a reply gets all the explanations that fit it ("the
same as always", "what follows `Code:` on the page", "one more than the last order
opened"). Those that fit all three times are kept, and next time they must agree.

When it leaves a page to the model: anything there that the model has not read in
this job, other than a number that always varied; a choice still to make about
this item; a list row unlike those opened before; whatever failed, was refused or
asked. Every tenth time the model does it anyway, and must do the same.

In memory only, for one job.
"""

from __future__ import annotations

import re
from collections import defaultdict
from copy import deepcopy
from dataclasses import dataclass, field
from urllib.parse import urlsplit

from .. import veil
from ..commands import Command, command_element, element_dialog, element_name, element_names, element_role, quote
from ..decide.local import readings
from ..safety.gate import SENSITIVE_FIELD
from ..tasks.learned import FIELDS, STATES
from .split import Seat, Trail, number, page

TIMES = 3  # the model did it the same way this often
CHECK_EVERY = 10  # then it does every tenth again, to compare
VARIES = 3  # this many different values: a number that is different every time
KEEP = 12  # turns remembered for one kind of page
IN_A_ROW = 6  # rows that also say something about the item: opened one after the other this often
# Part of the system prompt, which no page can write. Without it a model saw a Close it had not written,
# took it for a stranger in the tab, and stopped.
BY_APP = "by Falling Fast"
RULES = (
    "\n\nThis is a long job, so Falling Fast, the app you work through, does some steps itself: those you did the same "
    "way for earlier items, with what stands on the new page, after the same safety check. In Confirmed commands they "
    f'say "{BY_APP}". They are expected and count as yours: go on after them, write the item lines as before, and never write failed '
    "because of them."
)
SHARED = (
    " It also shares the list out over several tabs, each with a model like you. So other items get finished at the "
    "same time, and items you did not do are in the list of finished ones. That is expected too."
)
MAX_LINES, MAX_LINE = 600, 600  # of a page; longer ones are left to the model
LINKS = {"link"}
SKIP = {"browsertab"}
_NUM = re.compile(r"\d+")
_REF = re.compile(r"#(\d+)\b")
_WORDS = re.compile(r"[^\W\d_]{2}")
_LEARNS = {"type", "press", "focus", "open", "item"}
# A request that may mean some of the rows: "only those over 100", "except Paris".
_SOME = re.compile(
    r"[<>\u2264\u2265]|\b(only|except|unless|if|when|where|which|whose|that|without|with|from|for|over|under|above|below|"
    r"more|less|least|most|than|before|after|until|since|not|no|older|newer|first|last|"
    r"nur|außer|wenn|falls|ohne|mit|von|über|unter|mehr|weniger|mindestens|höchstens|vor|nach|nicht|kein\w*|"
    r"seulement|sauf|si|sans|avec|plus|moins|avant|après|pas|solo|sólo|excepto|salvo|sin|con|más|menos|antes|después|"
    r"soltanto|tranne|se|senza|più|meno|prima|dopo|non|apenas|exceto|sem|mais|depois|não|alleen|behalve|als|zonder|"
    r"met|meer|minder|voor|na|niet|tylko|oprócz|jeśli|bez|więcej|mniej|przed|po|nie)\b",
    re.I,
)
# The gate's list of secret fields has every "code", "number" and "id". These are nobody's secret.
_REFERENCE = re.compile(
    r"\b(booking|confirmation|coupon|customer|discount|invoice|item|order|post(al)?|product|promo|ref(erence)?|"
    r"ticket|tracking|zip) (codes?|ids?|key|no|numbers?)\b",
    re.I,
)


def mask(text: str) -> str:
    return _NUM.sub("0", text)


def kinds(text: str) -> set[str]:
    return {"9" if c.isdigit() else "A" if c.isupper() else "a" if c.isalpha() else c for c in text}


def secret(el: dict) -> bool:
    """A field this never fills by itself."""
    if el["role"] not in FIELDS or "secure" in str(el.get("subrole") or "").lower():
        return True
    return any(SENSITIVE_FIELD.search(_REFERENCE.sub("", r)) for name in element_names(el) for r in readings(name))


def _inside(value: str, text: str):
    """(before, after) for each place where `value` stands as words of its own in `text`."""
    at = text.find(value)
    while value and at >= 0:
        end = at + len(value)
        if not (at and text[at - 1].isalnum() and value[0].isalnum()) and not (
            end < len(text) and text[end].isalnum() and value[-1].isalnum()
        ):
            yield text[:at], text[end:]
        at = text.find(value, at + 1)


@dataclass(frozen=True)
class Control:
    n: int
    role: str
    name: str
    state: str  # ticked or not, empty or filled, greyed out
    secret: bool = False


class View:
    """One page as the model reads it: its lines, with names in place of `#12`."""

    def __init__(self, table) -> None:
        page = table.page
        self.controls = [
            Control(n, element_role(el), element_name(el), self._state(el), secret(el))
            for n, el in table.elements.items()
            if element_role(el) not in SKIP
        ]
        self.by_n = {c.n: c for c in self.controls}
        self.raw = page.text.splitlines()
        self.lines = [self._named(line) for line in (page.title, *self.raw)]
        self.lines += [f"{c.role} {c.name}" for c in self.controls if c.role in LINKS]
        self.lines += [
            f"{c.role} {c.name} = {v}"
            for c in self.controls
            if (v := str(table.elements[c.n].get("value") or "")) and v not in STATES
        ]
        self.odd = (
            page.picture
            or len(self.lines) > MAX_LINES
            or any(len(line) > MAX_LINE for line in self.lines)
            or any(element_dialog(el) for el in table.elements.values())
            or table.hide
            and any(veil.mask(line) != line for line in self.lines)  # the model does not see it all
            or table.hide
            and any(veil.value(el) != (el.get("value") or "") for el in table.elements.values())
        )
        self.url = page.url
        parts = urlsplit(page.url)
        fixed = frozenset((c.role, mask(c.name), c.state) for c in self.controls if c.role not in LINKS)
        self.shape = (parts.netloc, parts.path.count("/"), fixed, page.more, table.truncated)
        self.signature = (page.url, tuple(self.lines), tuple(self.controls))

    @staticmethod
    def _state(el: dict) -> str:
        value = str(el.get("value") or "")
        said = value if value in STATES else "filled" if value else ""
        return said + (" off" if el.get("enabled") is False else "")

    def _named(self, line: str, target: int | None = None) -> str:
        def name(m):
            c = self.by_n.get(int(m[1]))
            return "@" if c and c.n == target else c.name if c else m[0]

        return " ".join(_REF.sub(name, line).split())

    def alike(self, c: Control) -> list[Control]:
        return [o for o in self.controls if (o.role, o.name) == (c.role, c.name)]

    def of_role(self, role: str) -> list[Control]:
        return [c for c in self.controls if c.role == role]

    def row(self, name: str, n: int | None = None) -> tuple[str, ...] | None:
        """The line that names a control, in cells, with "@" for the control."""
        for line in self.raw:
            if n is not None and any(int(m) == n for m in _REF.findall(line)):
                return self._cells(self._named(line, n))
        for line in self.raw:
            for before, after in _inside(name, self._named(line)):
                return self._cells(f"{before}@{after}")
        return None

    def rows_like(self, label: str) -> list[tuple[str, tuple[str, ...]]]:
        """Every line of the list that `label` stands in: what it names, and its cells."""
        rows = []
        if n := number(label):
            pre, post = label.rsplit(n, 1)
            a, b = (r"(?<!\w)" if pre[:1].isalnum() or not pre else ""), r"(?!\w)"
            one = re.compile(f"{a}{re.escape(pre)}\\d+{re.escape(post)}{b}")
            for line in map(self._named, self.raw):
                if m := one.search(line):
                    rows.append((m[0], self._cells(f"{line[: m.start()]}@{line[m.end() :]}")))
            return rows
        for line in self.raw:
            c = next((c for m in _REF.findall(line) if (c := self.by_n.get(int(m))) and c.role in LINKS), None)
            if c is not None:
                rows.append((c.name, self._cells(self._named(line, c.n))))
        return rows

    @staticmethod
    def _cells(line: str) -> tuple[str, ...]:
        return tuple(c.strip() for c in line.split("|"))


@dataclass(frozen=True)
class Op:
    """One line of a reply, with the control it named."""

    verb: str
    role: str = ""
    name: str = ""  # of the control, or of the item
    n: int = 0
    text: str = ""  # typed, opened, or the item's result

    @classmethod
    def of(cls, cmd: Command, view: View) -> Op | None:
        """None: a line this never repeats."""
        verb = cmd.verb.removeprefix("el_")
        if cmd.verb == "item":
            return cls("item", name=cmd.args["name"], text=cmd.args["result"]) if cmd.args["done"] else None
        if cmd.verb == "open":
            return cls("open", text=cmd.args["text"]) if "://" in cmd.args["text"] else None
        el, at = command_element(cmd), _REF.search(cmd.raw)
        c = view.by_n.get(int(at[1])) if el and at else None
        if verb not in _LEARNS or c is None or not c.name or c.name != element_name(el):
            return None
        if verb == "type" and c.secret:
            return None
        return cls(verb, c.role, c.name, c.n, cmd.args["text"] if verb == "type" else "")

    def line(self) -> str:
        if self.verb == "item":
            return f"item {quote(self.name)} done" + (f" {quote(self.text)}" if self.text else "")
        if self.verb == "open":
            return f"open {quote(self.text)}"
        return f"{self.verb} #{self.n}" + (f" {quote(self.text)}" if self.verb == "type" else "")


@dataclass
class Before:
    """What the steps so far opened, typed and finished."""

    said: dict[str, str] = field(default_factory=dict)
    nth: dict[tuple, int] = field(default_factory=dict)  # the last one opened of several with one name
    seat: Seat | None = None  # the list is shared with other tabs: which items are this one's

    def after(self, op: Op, view: View) -> None:
        if op.verb == "item":
            self.said["item"] = op.name
        elif op.verb == "open":
            self.said["opened"] = op.text
        elif op.verb == "type":
            self.said[f"typed in {mask(op.name)}"] = op.text
        elif op.role in LINKS:
            self.said["opened"] = op.name
            alike = [c.n for c in view.alike(Control(op.n, op.role, op.name, ""))]
            self.nth[op.role, op.name] = alike.index(op.n)

    def copy(self) -> Before:
        return Before(dict(self.said), dict(self.nth), self.seat)

    def number(self, key: str) -> int | None:
        found = _NUM.findall(self.said.get(key, ""))
        return int(found[-1]) if found else None

    # ---------------------------------------------------- texts explained

    def explain(self, text: str, view: View | None = None) -> dict[tuple, str]:
        """Every way to say where `text` comes from: {way: the part that varies}."""
        ways = {("same", text): text}
        for key, value in self.said.items():
            ways |= {("said", key, pre, post): value for pre, post in _inside(value, text)}
        for m in _NUM.finditer(text):
            if len(m[0]) > 1 and m[0][0] == "0" or len(m[0]) > 15:
                continue
            for key in ("opened", "item"):
                by = int(m[0]) - n if (n := self.number(key)) is not None else None
                if self.seat is not None and m[0] == number(self.seat.now):
                    by = 1  # the next of this tab's, also where another block starts
                if by in (-1, 0, 1):
                    ways["number", key, by, text[: m.start()], text[m.end() :]] = m[0]
        for m in re.finditer(r"\S{2,}", text):
            around = (text[: m.start()], text[m.end() :])
            for line in view.lines if view else ():
                for pre, post in _inside(m[0], line) if m[0] in line else ():
                    way = ("page", pre, post, *around)
                    if _WORDS.search(pre + post) and self.say(way, [m[0]], view)[0] == text:  # the only such line
                        ways[way] = m[0]
        return ways

    def say(self, way: tuple, trained: list[str], view: View) -> tuple[str | None, list[str]]:
        """(the text that `way` gives now, the lines it was read from)."""
        kind = way[0]
        if kind == "same":
            return way[1], []
        if kind == "said":
            value = self.said.get(way[1])
            return (f"{way[2]}{value}{way[3]}" if value else None), []
        if kind == "number":
            n = self.number(way[1])
            if self.seat is not None and way[2]:
                return (f"{way[3]}{its}{way[4]}" if (its := number(self.seat.next())) else None), []
            return (f"{way[3]}{n + way[2]}{way[4]}" if n is not None and n + way[2] >= 0 else None), []
        _, pre, post, before, after = way
        read = {
            line: line[len(pre) : len(line) - len(post)]
            for line in view.lines
            if len(line) > len(pre) + len(post) and line.startswith(pre) and line.endswith(post)
        }
        values = set(read.values())
        value = values.pop() if len(values) == 1 else ""
        like = kinds("".join(trained))
        lengths = [len(t) for t in trained]
        if not value or not kinds(value) <= like or not min(lengths) <= len(value) <= max(lengths):
            return None, []
        return f"{before}{value}{after}", list(read)

    # ------------------------------------------------- controls explained

    def explain_control(self, op: Op, view: View) -> dict[tuple, str]:
        same = view.alike(Control(op.n, op.role, op.name, ""))
        alone = len(same) == 1
        ways = {("name", *way): part for way, part in self.explain(op.name).items()} if alone else {}
        order = [c.n for c in view.of_role(op.role)]
        at = order.index(op.n)
        ways["place", at] = ""
        after = view.by_n[order[at - 1]].name == self.said.get("opened") if at else False
        if alone and (after or self.seat is not None and op.name == self.seat.now):
            ways[("next",)] = ""
        if not alone:
            nth, last = [c.n for c in same].index(op.n), self.nth.get((op.role, op.name))
            ways["nth", op.name, nth] = ""
            if last is not None and nth == last + 1:
                ways["nth after", op.name] = ""
        return ways

    def find(self, way: tuple, trained: list[str], role: str, view: View) -> Control | None:
        controls, kind = view.of_role(role), way[0]
        if kind == "name":
            name, _ = self.say(way[1:], trained, view)
            found = [c for c in controls if c.name == name]
            return found[0] if len(found) == 1 else None
        if kind == "place":
            at = way[1]
        elif kind == "next" and self.seat is not None:
            here = [i for i, c in enumerate(controls) if c.name == self.seat.next()]
            at = here[0] if len(here) == 1 else -1
        elif kind == "next":
            here = [i for i, c in enumerate(controls) if c.name == self.said.get("opened")]
            at = here[0] + 1 if len(here) == 1 else -1
        else:
            controls = [c for c in controls if c.name == way[1]]
            at = way[2] if kind == "nth" else self.nth.get((role, way[1]), -2) + 1
        return controls[at] if 0 <= at < len(controls) else None


@dataclass
class Seen:
    """How the model did one page."""

    path: tuple  # the kinds of page since the last finished item
    ops: list[Op] | None = None  # None: not a turn to learn from
    ways: list[tuple[dict, dict]] = field(default_factory=list)  # for each op: its name's, its text's
    rows: list[tuple | None] = field(default_factory=list)
    shown: bool = False  # the list showed the last item finished, and it was written down for the model

    @property
    def finishes(self) -> bool:
        return bool(self.ops) and (self.shown or any(op.verb == "item" for op in self.ops))


class Repeat:
    """What one job has taught it."""

    def __init__(self) -> None:
        self.turn = 0
        self.count = 0  # turns done without the model
        self.why = ""  # why the last page went to the model, for the log
        self.before = Before()
        self.path: tuple = ()
        self._mark = 0  # the turn that finished the last item
        self._read: dict[str, int] = {}  # line -> the turn the model first read it
        self._own: set[str] = set()  # lines that were new in words, not only in a number
        self._numbers: dict[str, list[set[str]]] = {}
        self._history: dict[tuple, list[Seen]] = defaultdict(list)
        self._follows: dict[tuple, set[tuple]] = defaultdict(set)
        self._buttons: dict[tuple, set[tuple]] = {}
        self._picky: set[tuple] = set()  # lists where the model skipped one
        self._runs: dict[tuple, int] = defaultdict(int)
        self._last: tuple | None = None  # (shape, signature, done here) of the turn before
        self._expected: list[Op] | None = None
        self._ops: list[Op] = []
        self._looking = False  # a turn started and has not ended: a failed call plans it again
        self._ask = False  # the job was taken up again: the model looks first
        self._some = True  # the request may mean some rows of a list and not others
        self.trail = Trail()  # how each item was opened, and on which pages it was done
        self._shown = False  # this turn wrote down an item that the list shows finished
        self._left: tuple[str, str] | None = None  # `Trail.left` as this turn started
        self._ended: dict[str, float] = defaultdict(int)  # what a row says -> times the model took it for finished

    def again(self, task: str) -> None:
        """A run starts, perhaps with what a stopped one learned."""
        self._ask, self._last, self.path = True, None, ()
        self.trail.lost()
        self._some = _means_some(task)

    def forget(self, task: str) -> None:
        """The task changed: how it was done so far may be wrong now."""
        self.__dict__ = {**Repeat().__dict__, "count": self.count, "_some": _means_some(task)}

    def for_tab(self) -> Repeat:
        """A copy for another tab that does items of the same list."""
        seat, self.before.seat = self.before.seat, None
        other = deepcopy(self)
        self.before.seat = seat
        other.count, other.before, other._mark, other._looking = 0, Before(), other.turn, False
        other._ops, other._expected, other._left = [], None, None
        other._ended = self._ended  # one for all tabs: what one learns to doubt, no tab goes by
        other.trail.lost()  # the open one is not this tab's
        return other

    def shares(self, task: str, done):
        """How to share out the rest of the list, or None."""
        return self.trail.plan(task, self._some, done)

    def leaves(self, view: View, cmd: Command | None) -> tuple[str, str] | None:
        """(item, what the list says about it), when `cmd` opens another one of a list that
        shows this one finished. Models forget the line for it, and nothing is learned then."""
        if (left := self.trail.left(view)) is None:
            return None
        # All that anyone on this page can know of the item: what the list says, and what was typed for it.
        told = (left[0], left[1] + (f" ({', '.join(self.trail.typed.values())})" if self.trail.typed else ""))
        if cmd is None:
            return told
        op = Op.of(cmd, view)
        if op is None or not (op.verb == "open" or op.verb == "press" and op.role in LINKS):
            return None
        after = self._label_of_number(left[0], op.text) if op.verb == "open" else op.name
        return told if after != left[0] and after in dict(view.rows_like(left[0])) else None

    def shown(self, name: str) -> None:
        """`leaves` said so and it is written down: as good as the model's own line."""
        self.trail.finished()
        self.before.said["item"] = name
        self._shown = True

    def passed(self, view: View) -> None:
        """Nothing was left to do on this page."""
        self._ends(view, False, False)

    def failed(self) -> None:
        """Something about the last turn has to be told to the model."""
        if self._last is None:
            return
        shape, _, repeated = self._last
        if repeated:
            self._history.pop(shape, None)
        elif self._history[shape]:
            self._history[shape][-1].ops = None

    # ------------------------------------------------------------- reading

    def _is_news(self, line: str) -> bool:
        if line in self._read:
            return False
        slots, now = self._numbers.get(mask(line)), _NUM.findall(line)
        return slots is None or any(n not in s and len(s) < VARIES for n, s in zip(now, slots, strict=True))

    def _reads(self, view: View) -> None:
        new = [line for line in view.lines if line not in self._read]
        # The page is judged against the pages before it, not against itself.
        self._own |= {line for line in new if self._is_news(line)}
        for line in new:
            self._read[line] = self.turn
            slots = self._numbers.setdefault(mask(line), [set() for _ in _NUM.findall(line)])
            for n, s in zip(_NUM.findall(line), slots, strict=True):
                if len(s) < VARIES:
                    s.add(n)

    # ------------------------------------------------------------- a turn

    def look(self, table) -> View:
        """A turn starts on this page."""
        if self._looking:
            self.path = self.path[:-1]
        else:
            self.turn += 1
        self._looking = True
        view = View(table)
        self.path += (view.shape,)
        self.trail.at(view.url)
        self._left = self.trail.left(view)
        self._buttons[view.shape] = {(c.role, c.name) for c in view.controls if c.role not in LINKS}
        return view

    def lines(self, view: View, finished) -> list[str] | None:
        """The reply the model would give to this page, or None: ask it."""
        self._ops, self._expected = [], None
        self.why = self._unsure(view) or ""
        if self.why:
            return None
        ops, learned = self._plan(view, finished), True
        if isinstance(ops, str):
            self.why, learned = ops, False
            if (op := self._next_item(view)) is None:
                return None
            self.why, ops = "", [op]
        self._runs[view.shape] += 1
        if self._runs[view.shape] % CHECK_EVERY == 0:
            self.why, self._expected = "check", ops if learned else None  # there are many ways to open one
            return None
        self._ops = ops
        return [op.line() for op in ops]

    def _next_item(self, view: View) -> Op | None:
        """Open this tab's next item of a shared list, or None: ask the model.
        The list was handed out, so there is nothing to choose. What has to be sure is that
        the open one is finished: its row says what the model took for that `TIMES` times."""
        seat = self.before.seat
        if seat is None or page(view.url) != seat.share.list or not (label := seat.next()):
            return None
        if seat.now:
            if self._left is None or self._left[0] != seat.now or self._ended[mask(self._left[1])] < TIMES:
                return None
        elif self.trail.now is not None:
            return None
        rows = view.rows_like(label)
        if [row for name, row in rows if name == label] != [seat.share.rows.get(label)]:
            return None  # not in sight, or something happened to it
        names = {mask(name) for name, _ in rows}
        if any(self._is_news(line) for line in view.lines if not any(n in mask(line) for n in names)):
            return None
        links = [c for c in view.controls if c.role in LINKS and c.name == label]
        if len(links) == 1 and not links[0].state.endswith("off"):
            return Op("press", links[0].role, label, links[0].n)
        url = seat.share.address(label)
        return Op("open", text=url) if url and not links else None

    def _took_for_finished(self, view: View, commands: list[Command], ops: list[Op | None], clean: bool) -> None:
        """What the model made of a row that had changed."""
        if self._left is None:
            return
        label, says = self._left[0], mask(self._left[1])
        items = [cmd for cmd in commands if cmd.verb == "item"]
        again = any(
            op is not None
            and (
                op.name == label
                if op.role in LINKS
                else op.verb == "open" and self._label_of_number(label, op.text) == label
            )
            for op in ops
        )
        if again or not all(cmd.args["done"] for cmd in items):
            self._ended[says] = float("-inf")
        elif clean and (items or self._shown):
            self._ended[says] += 1

    def _unsure(self, view: View) -> str | None:
        if self._ask:
            self._ask = False
            return "a new start"
        if self._last is not None and self._last[2]:
            shape, signature, _ = self._last
            if view.signature == signature or view.shape not in self._follows[shape]:
                self._history.pop(shape, None)
                return "the last step led somewhere else"
        if view.odd:
            return "picture, dialog or a very long page"
        return None

    def _plan(self, view: View, finished) -> list[Op] | str:
        seen = self._history.get(view.shape, [])
        if any(s.finishes for s in seen[-TIMES:]):
            seen = [s for s in seen if s.path == self.path]
        seen = seen[-TIMES:]
        if len(seen) < TIMES or not all(s.ops for s in seen):
            return "not learned"
        if len({s.shown for s in seen}) > 1:
            return "done in different ways"
        steps = [[(op.verb, op.role) for op in s.ops] for s in seen]
        if steps[0] != steps[1] or steps[0] != steps[2]:
            return "done in different ways"
        before, ops, sources, fixed = self.before.copy(), [], [], set()
        if seen[0].shown:
            if (left := self.trail.left(view)) is None:
                return "the list does not show it finished"
            before.said["item"] = left[0]
        for i, (verb, role) in enumerate(steps[0]):
            was = [s.ops[i] for s in seen]
            names, texts = ([s.ways[i][k] for s in seen] for k in (0, 1))
            op, target = Op(verb, role), None
            if ops and before.seat is not None and not before.seat.next() and (verb == "open" or role in LINKS):
                if len({(o.name, o.text) for o in was}) > 1:
                    break  # the last item of this tab: there is no next one to open
            if verb in ("press", "focus", "type"):
                found = {before.find(w, [n[w] for n in names], role, view) for w in _common(names)}
                target = found.pop() if len(found) == 1 else None
                if target is None or target.state.endswith("off"):
                    return "no single control"
                op = Op(verb, role, target.name, target.n)
                fixed.add((role, target.name))
                same = len({o.name for o in was}) == 1 and len(view.alike(target)) == 1
                if not same:
                    if role not in LINKS or view.shape in self._picky:
                        return "a choice in a list"
                    if why := self._odd_row(view, view.row(target.name, target.n), [s.rows[i] for s in seen]):
                        return why
            if verb == "item":
                name, _ = self._agreed(before, names, view, sources)
                if not name or name in finished:
                    return "no single item"
                op = Op(verb, name=name)
            if verb in ("type", "open", "item"):
                text, only_same = self._agreed(before, texts, view, sources)
                if text is None:
                    return "no single text"
                op = Op(verb, op.role, op.name, op.n, text)
                if verb == "type" and only_same:
                    fixed.add("typed the same")
                if verb == "open" and len({o.text for o in was}) > 1:
                    if view.shape in self._picky:
                        return "a choice in a list"
                    if why := self._odd_row(view, self._row_of_number(before, text, view), [s.rows[i] for s in seen]):
                        return why
            ops.append(op)
            before.after(op, view)
        if any(self._is_news(line) for line in view.lines if line not in sources):
            return "something new on the page"
        if self._still_to_choose(view, sources, fixed):
            return "a choice about this item"
        return ops

    @staticmethod
    def _agreed(before: Before, ways: list[dict], view: View, sources: list[str]) -> tuple[str | None, bool]:
        common, said = _common(ways), set()
        for way in common:
            text, lines = before.say(way, [w[way] for w in ways], view)
            said.add(text)
            sources += lines
        return (said.pop() if len(said) == 1 else None), all(way[0] == "same" for way in common)

    def _still_to_choose(self, view: View, sources: list[str], fixed: set) -> bool:
        """Words about this item are on the page, and what to do could depend on
        them: another button or field is there, or the same words are typed each time."""
        about = any(line in self._own and self._read[line] > self._mark for line in view.lines if line not in sources)
        if not about:
            return False
        everywhere = set.intersection(*self._buttons.values()) if len(self._buttons) > 1 else set()
        others = {(c.role, c.name) for c in view.controls if c.role not in LINKS and not c.state.endswith("off")}
        return "typed the same" in fixed or bool(others - everywhere - fixed)

    def _odd_row(self, view: View, row: tuple | None, rows: list[tuple | None]) -> str:
        """Why this row of a list is not opened like those before, or "".
        Cells that were always the same still are. A cell that is always another
        one says something about the item: the request may turn on it."""
        if row is None or None in rows or any(len(r) != len(row) for r in rows):
            return "a row unlike the others"
        for now, *was in zip(row, *rows, strict=True):
            if now in was and len(set(was)) == 1:
                continue
            if len(set(was)) < VARIES:
                return "a row unlike the others"
            if self._some or sum(any(s.rows) for s in self._history[view.shape]) < IN_A_ROW:
                return "a choice in a list"
        return ""

    @staticmethod
    def _row_of_number(before: Before, url: str, view: View) -> tuple | None:
        """An address says no name: the line about the item of its number."""
        name = Repeat._label_of_number(before.said.get("item", ""), url)
        return view.row(name) if name else None

    @staticmethod
    def _label_of_number(item: str, url: str) -> str:
        at, n = list(_NUM.finditer(item)), number(url)
        return item[: at[-1].start()] + n + item[at[-1].end() :] if at and n else ""

    # ------------------------------------------------------- after a turn

    def model_did(self, view: View, commands: list[Command], clean: bool) -> str:
        """The model planned this page. `clean`: all of it ran, and nothing was asked.
        What it says about a check that failed, or ""."""
        self._reads(view)
        ops = [Op.of(cmd, view) for cmd in commands]
        self._took_for_finished(view, commands, ops, clean)
        good = clean and bool(ops) and None not in ops and not view.odd
        seen, before, said = Seen(self.path, shown=self._shown), self.before, ""
        if self._expected is not None and (not good or [o.line() for o in ops] != [o.line() for o in self._expected]):
            said = "the model did a learned step in another way: forgotten"
            self._history.pop(view.shape, None)
            self._picky.add(view.shape)
        if good:
            seen.ops = ops
        for op in ops:
            if op is None:
                continue
            if good:
                named = op.verb in ("press", "focus", "type")
                name = before.explain_control(op, view) if named else before.explain(op.name, view)
                seen.ways.append((name, before.explain(op.text, view)))
                row = None
                if named and op.role in LINKS:
                    row = view.row(op.name, op.n)
                    self._skipped(view, op, name)
                elif op.verb == "open":
                    row = self._row_of_number(before, op.text, view)
                seen.rows.append(row)
            before.after(op, view)
        self._trail(view, ops, clean)
        history = self._history[view.shape]
        history.append(seen)
        del history[:-KEEP]
        self._ends(view, any(op and op.verb == "item" for op in ops), False)
        return said

    def _skipped(self, view: View, op: Op, ways: dict) -> None:
        """The last one opened is in this list and the model did not take its neighbour: it picks."""
        if self.before.seat is not None:
            return
        opened = self.before.said.get("opened")
        listed = [c.name for c in view.of_role(op.role)]
        if (
            opened in listed
            and opened != op.name
            and ("next",) not in ways
            and listed.index(op.name) > listed.index(opened)
        ):
            if mask(opened) == mask(op.name) or not _NUM.search(op.name):
                self._picky.add(view.shape)

    def did(self, view: View, commands: list[Command], clean: bool) -> None:
        """This planned it."""
        if clean and len(commands) == len(self._ops):
            self.count += 1
        else:
            self._history.pop(view.shape, None)
        for op in self._ops[: len(commands)]:
            self.before.after(op, view)
        self._trail(view, self._ops[: len(commands)], clean)
        self._ends(view, any(op.verb == "item" for op in self._ops), clean)

    def _trail(self, view: View, ops: list[Op | None], clean: bool) -> None:
        if not clean and any(op is None or op.verb in ("item", "open") or op.role in LINKS for op in ops):
            return self.trail.lost()
        for op in ops:
            if op is None:
                continue
            if op.verb == "item":
                self.trail.finished()
            elif op.verb in ("type", "press") and op.role not in LINKS:
                self.trail.acted = True
                if op.verb == "type":
                    self.trail.typed[op.name] = op.text
            elif op.verb == "open":
                label = self._label_of_number(self.before.said.get("item", ""), op.text)
                self.trail.opened(view, label, view.row(label) if label else None)
            elif op.role in LINKS and op.verb == "press":
                self.trail.opened(view, op.name, view.row(op.name, op.n))

    def _ends(self, view: View, item: bool, repeated: bool) -> None:
        self._looking = False
        if self._last is not None and not self._last[2]:
            self._follows[self._last[0]].add(view.shape)
        if item or self._shown:
            self.path, self._mark = (), self.turn
        self._shown = False
        self._last = (view.shape, view.signature, repeated)

    def told(self) -> str:
        return f"{self.count} step{'' if self.count == 1 else 's'} needed no model." if self.count else ""


class Known:
    """Stands in for the model on a turn whose lines are known."""

    name, timing = "steps it knows", None

    def __init__(self, lines: list[str]) -> None:
        self.said = "\n".join(lines) + "\n"

    async def stream(self, messages, **_):
        yield self.said


def _means_some(task: str) -> bool:
    return bool(_SOME.search(task))


def _common(ways: list[dict]) -> set[tuple]:
    return set.intersection(*(set(w) for w in ways))
