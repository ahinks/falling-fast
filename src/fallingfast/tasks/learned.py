"""Requests it has done before, kept as steps it can repeat without a model.

A finished task leaves a `Learned`: the request, and steps that name controls
("press the button Export"), never positions, page text or words the model
made up. The user sees them and presses Keep; only then are they written to
learned.json. The next time the request comes, server/routines.py replays them
through the safety gate, and the model takes over at the first surprise.

The idea is Paraglide's; the code is ours.
"""

from __future__ import annotations

import json
import os
import re
import secrets
import tempfile
import time
from dataclasses import asdict, dataclass, field, replace
from pathlib import Path
from urllib.parse import parse_qsl, quote_plus, unquote, urlsplit, urlunsplit

from ..commands import (
    MUTATING,
    Command,
    command_element,
    element_dialog,
    element_name,
    element_names,
    parse_line,
    quote,
)
from ..decide.local import readings
from ..elements import ACTIONABLE, ElementTable
from ..redact import redact
from ..safety.gate import SENSITIVE_FIELD

FILE_NAME = "learned.json"
MAX_STEPS = 40
MAX_LEARNED = 200
UNUSED_S = 90 * 86400  # not used for this long: forgotten
MAX_FAILS = 2  # the model had to take over this often in a row: forgotten
SLOW_S = 3.0  # how long a control may take to show up
FIXED_WORDS = 3  # other words may only take the place of typed ones when this many stay the same
KEYS = {"return", "escape", "tab", "shift+tab", "up", "down", "pageup", "pagedown"}
FIELDS = {"AXTextField", "AXSearchField", "AXTextArea", "AXComboBox", "AXPopUpButton", "field", "combobox"}
CHECKBOXES = {"AXCheckBox", "checkbox"}
# What a press switches over. Repeating it helps only from the same state: a
# second press on a ticked box would clear it.
STATES = {"checked", "not checked", "pressed", "not pressed", "open", "closed"}
# `where` for what was learned on a desktop of the assistant's own.
OWN_DESKTOP = "Own desktop"
APP = "app"  # an `open` step's role when its text is an app or folder, not an address
_WORD = re.compile(r"\S+")
_EDGE = " \t\"'“”‘’.,;:!?()[]"
# A second request in the same breath: "chairs and put two in the basket".
_JOIN = re.compile(r"[,;:!?]|\.\s|\b(and|then|but|or|und|dann|oder|et|puis|ou|y|luego|e|poi)\b", re.I)
_QUESTION = re.compile(
    r"\?|\b(what|which|who|whose|when|where|why|how|tell me|let me know|check|find out|look up|read|compare|"
    r"summari[sz]e|(?<!\ba )(?<!\bthe )(?<!\bmy )list|cheapest|latest|count)\b",
    re.I,
)
_TOKEN = re.compile(r"(?=\S*\d)(?=\S*[A-Za-z])[\w~.-]{20,}")  # an id or key in an address


class LearnedError(ValueError):
    """learned.json, or a change to it, that cannot be used. The message is for the user."""


def plain(text: str, limit: int) -> bool:
    return 0 < len(text) <= limit and text.isprintable() and bool(text.strip()) and redact(text) == text


@dataclass(frozen=True)
class _Word:
    text: str  # without capitals and punctuation around it
    start: int
    end: int


def split(text: str) -> list[_Word]:
    out = []
    for m in _WORD.finditer(text):
        core = m.group().strip(_EDGE)
        if core:
            at = m.start() + m.group().index(core)
            out.append(_Word(core.casefold(), at, at + len(core)))
    return out


def _same(text: str) -> tuple[str, ...]:
    return tuple(w.text for w in split(text))


@dataclass(frozen=True)
class Step:
    action: str  # press | focus | type | open | key | scroll
    role: str = ""
    label: str = ""
    # type: which words of the request to type, as (first, how many).
    words: tuple[int, int] | None = None
    # open: the address without what follows a "?"; key: the key; scroll: "dx dy" in screenfuls;
    # press: the state (STATES) the control was in before, when it has one.
    text: str = ""
    # open: what followed the "?", each value being words of the request.
    query: tuple[tuple[str, int, int], ...] = ()
    changed: bool = False  # the screen showed a change after it

    def payload(self) -> dict:
        return {k: v for k, v in asdict(self).items() if v or k == "action"}

    @classmethod
    def read(cls, d: dict, request: str) -> Step:
        n = len(split(request))
        words = tuple(d["words"]) if d.get("words") else None
        query = tuple((str(k), int(i), int(c)) for k, i, c in d.get("query", ()))
        step = cls(
            d["action"],
            d.get("role", ""),
            d.get("label", ""),
            words,
            d.get("text", ""),
            query,
            d.get("changed") is True,
        )
        spans = [*([words] if words else []), *((i, c) for _, i, c in query)]
        ok = all(type(i) is type(c) is int and 0 <= i and 1 <= c and i + c <= n for i, c in spans)
        if step.action in ("press", "focus", "type"):
            ok = ok and step.role in ACTIONABLE and plain(step.label, 200) and (step.action == "type") == bool(words)
            ok = ok and (step.text in STATES if step.text or step.role in CHECKBOXES else True)
        elif step.action == "open":
            ok = ok and (app_name(step.text) if step.role == APP else address(step.text) is not None)
        elif step.action == "key":
            ok = ok and step.text in KEYS
        else:
            ok = ok and step.action == "scroll" and bool(re.fullmatch(r"-?\d+(\.\d+)? -?\d+(\.\d+)?", step.text))
        if not ok:
            raise ValueError("not a step")
        return step

    def say(self, request: str) -> str:
        """The step for people, in the words of this request."""
        name = quote(self.label[:80])
        match self.action:
            case "press":
                return f"Press {name}"
            case "focus":
                return f"Click into {name}"
            case "type":
                return f"Type {quote(said(request, self.words))} into {name}"
            case "open" if self.role == APP:
                return f"Open {self.text}"
            case "open":
                where = urlsplit(self.text)
                asks = " ".join(quote(said(request, (i, c))) for _, i, c in self.query)
                return f"Open {where.netloc}{where.path.rstrip('/')}" + (f" for {asks}" if asks else "")
            case "key":
                return f"Press {self.text}"
        dx, dy = map(float, self.text.split())
        return "Scroll " + (("down" if dy > 0 else "up") if abs(dy) >= abs(dx) else ("right" if dx > 0 else "left"))


def said(request: str, span: tuple[int, int]) -> str:
    """The words at `span`, as the user wrote them."""
    ws = split(request)
    return request[ws[span[0]].start : ws[span[0] + span[1] - 1].end]


def span_of(request: str, text: str) -> tuple[int, int] | None:
    """Where in the request `text` was said, or None."""
    if "\n" in text:
        return None
    want, have = _same(text), _same(request)
    if not want:
        return None
    return next(((i, len(want)) for i in range(len(have) - len(want) + 1) if have[i : i + len(want)] == want), None)


def address(url: str) -> tuple[str, str] | None:
    """(the address up to a "?", what follows it), or None when it may hold something private."""
    try:
        u = urlsplit(url)
        host = u.hostname
        u.port  # noqa: B018  (raises on a port that is not one)
    except ValueError:
        return None
    if u.scheme not in ("http", "https") or not host or u.username is not None or u.fragment:
        return None
    if not plain(url, 500) or _TOKEN.search(unquote(u.path)):
        return None
    return urlunsplit((u.scheme, u.netloc, u.path, "", "")), u.query


def app_name(text: str) -> bool:
    """A name to open by, never a path or an address."""
    return plain(text, 80) and not re.search(r"[/\\:~]", text)


def site(table: ElementTable | None) -> str:
    try:
        return urlsplit(table.page.url).netloc.lower() if table and table.page else ""
    except ValueError:
        return ""


@dataclass(frozen=True)
class Bound:
    """A step for one request: what a replay runs."""

    step: Step
    request: str
    label: str
    text: str = ""

    @property
    def action(self) -> str:
        return self.step.action

    @property
    def role(self) -> str:
        return self.step.role

    @property
    def changed(self) -> bool:
        return self.step.changed

    @property
    def on_table(self) -> bool:
        return self.action in ("press", "focus", "type")

    def opens(self, width: int, height: int) -> Command | None:
        """An `open`, which needs nothing on screen: an empty desktop has no controls."""
        cmd = parse_line(f"open {quote(self.text)}", width=width, height=height) if self.action == "open" else None
        return cmd if isinstance(cmd, Command) else None

    def resolve(self, table: ElementTable, request: str = "") -> Command | None:
        w, h = table.width, table.height
        if self.action == "open":
            return self.opens(w, h)
        if self.action == "key":
            line = f"press {self.step.text}"
        elif self.action == "scroll":
            dx, dy = map(float, self.step.text.split())
            line = f"scroll {w // 2} {h // 2} {round(dx * w)} {round(dy * h)}"
        else:
            hit = only(table, self.role, self.label)
            if hit is None:
                return None
            n, el = hit
            if el.get("enabled") is False or element_dialog(el) or (self.action == "type" and private(el)):
                return None
            if self.step.text and el.get("value") != self.step.text:
                return None
            line = f"{self.action} #{n}" + (f" {quote(self.text)}" if self.action == "type" else "")
        cmd = parse_line(line, width=w, height=h, elements=table)
        return cmd if isinstance(cmd, Command) else None


def only(table: ElementTable, role: str, label: str) -> tuple[int, dict] | None:
    """The one control with this role and name. None when there is not exactly one, or it cannot be told."""
    if table.truncated:
        return None
    want = label.casefold()
    hits = [(n, el) for n, el in table.elements.items() if el["role"] == role and element_name(el).casefold() == want]
    return hits[0] if len(hits) == 1 and not hits[0][1].get("twin") else None


def private(el: dict) -> bool:
    if el["role"] not in FIELDS or "secure" in str(el.get("subrole") or "").lower():
        return True
    return any(SENSITIVE_FIELD.search(r) for name in element_names(el) for r in readings(name))


@dataclass(frozen=True)
class Learned:
    request: str
    where: str  # the app, or the site its first step needs; "" when it opens that itself
    steps: tuple[Step, ...]
    # "": the steps are all of it; "answer": the model reads the screen and
    # answers at the end; "rest": the model does what is left.
    ends: str = ""
    tokens: int = 0  # what the task used when the model did it
    id: str = field(default_factory=lambda: secrets.token_hex(6))
    name: str = ""
    on: bool = True
    kept: float = 0.0
    used: float = 0.0
    uses: int = 0
    fails: int = 0
    saved: int = 0

    @classmethod
    def read(cls, d: dict) -> Learned:
        known = {k: d[k] for k in cls.__dataclass_fields__ if k in d}
        one = cls(**{**known, "steps": tuple(Step.read(s, d["request"]) for s in d["steps"])})
        numbers = (one.tokens, one.kept, one.used, one.uses, one.fails, one.saved)
        texts = (one.request, one.where, one.ends, one.id, one.name)
        if not (
            all(isinstance(t, str) for t in texts)
            and all(isinstance(n, (int, float)) for n in numbers)
            and plain(one.request, 512)
            and 1 <= len(one.steps) <= MAX_STEPS
            and one.ends in ("", "answer", "rest")
        ):
            raise ValueError("not a learned request")
        return one

    def payload(self) -> dict:
        return {**asdict(self), "steps": [s.payload() for s in self.steps]}

    def wire(self) -> dict:
        return dict(
            id=self.id, request=self.request, name=self.name, where=self.where, on=self.on, ends=self.ends,
            steps=[s.say(self.request) for s in self.steps], uses=self.uses, used=self.used, saved_tokens=self.saved,
        )  # fmt: skip

    def places(self) -> list[tuple[int, int]]:
        """The words another request may change: typed ones, said once, with
        fixed words between them and enough fixed words around them."""
        have = _same(self.request)
        spans = {s.words for s in self.steps if s.words} | {(i, c) for s in self.steps for _, i, c in s.query}
        spans = sorted(spans)
        apart = all(a + n < b for (a, n), (b, _) in zip(spans, spans[1:], strict=False))
        once = all(sum(have[i : i + n] == have[a : a + n] for i in range(len(have))) == 1 for a, n in spans)
        return spans if apart and once and len(have) - sum(n for _, n in spans) >= FIXED_WORDS else []

    def fit(self, request: str) -> tuple[Bound, ...] | None:
        """The steps for `request`, or None when it asks for something else."""
        mine, theirs = _same(self.request), _same(request)
        if self.name and theirs in (_same(self.name), ("run", *_same(self.name))):
            request, theirs = self.request, mine
        if mine == theirs:
            return self._bind(request, {})
        found = list(self._fill(mine, theirs, self.places(), request))
        return self._bind(request, found[0]) if len(found) == 1 else None

    @staticmethod
    def _fill(mine, theirs, places, request, at=0, their_at=0):
        """Every way to read `theirs` as `mine` with other words in `places`: {old span: new span}."""
        if not places:
            if at and mine[at:] == theirs[their_at:]:
                yield {}
            return
        (first, count), later = places[0], places[1:]
        lead = first - at
        if mine[at:first] != theirs[their_at : their_at + lead]:
            return
        start = their_at + lead
        for n in range(1, count + 3):
            if start + n > len(theirs):
                return
            new = said(request, (start, n))
            if _JOIN.search(new) or not plain(new, 200):
                return
            # A fixed word must follow, or the sentence ends.
            after = first + count
            if mine[after : after + 1] == theirs[start + n : start + n + 1]:
                if later:
                    for rest in Learned._fill(mine, theirs, later, request, after, start + n):
                        yield {(first, count): (start, n), **rest}
                elif mine[after:] == theirs[start + n :]:
                    yield {(first, count): (start, n)}

    def _bind(self, request: str, new: dict) -> tuple[Bound, ...] | None:
        swap = [(said(self.request, old), said(request, now)) for old, now in new.items()]
        swap = [(a, b) for a, b in swap if a.casefold() != b.casefold()]

        def other(text: str) -> str:
            for a, b in swap:
                text = re.sub(rf"(?<!\w){re.escape(a)}(?!\w)", lambda _, b=b: b, text, flags=re.I)
            return text

        out = []
        for s in self.steps:
            label, text = other(s.label), ""
            if s.words:
                text = said(request, new.get(s.words, s.words))
            elif s.action == "open":
                asks = [(k, said(request, new.get((i, c), (i, c)))) for k, i, c in s.query]
                text = s.text + ("?" + "&".join(f"{quote_plus(k)}={quote_plus(v)}" for k, v in asks) if asks else "")
                # The old words are part of the address itself: it leads to the old thing.
                path = re.sub(r"[\W_]+", " ", unquote(s.text)).casefold()
                if any(" ".join(_same(a)) in path for a, _ in swap):
                    return None
            if any(a.casefold() in label.casefold() and b.casefold() not in label.casefold() for a, b in swap):
                return None
            out.append(Bound(s, request, label, text))
        return tuple(out)


@dataclass(frozen=True)
class Replay:
    """One request being replayed: what server/routines.py runs."""

    learned: Learned
    request: str
    steps: tuple[Bound, ...]

    @property
    def ends(self) -> str:
        return self.learned.ends

    def handoff(self, done: int) -> str:
        did = "; ".join(b.step.say(self.learned.request) for b in self.steps[:done]) or "nothing yet"
        if done == len(self.steps) and self.ends == "answer":
            return (
                f"These steps are already done, do not repeat them: {did}. "
                "Read what is on screen now, and finish the request with your answer."
            )
        return (
            f"Repeating what worked last time, these steps are already done: {did}. "
            "Check the screen and finish the request. Do not repeat a step that worked."
        )


def signature(table: ElementTable | None):
    if table is None:
        return None
    shown = tuple(
        (e["role"], element_name(e), e.get("value"), e.get("enabled")) for e in table.elements.values()
        if e["role"] != "browsertab"
    )  # fmt: skip
    return shown, (table.page.url, table.page.title, table.page.text) if table.page else None


class Recorder:
    """Watches one task and notes the steps it could repeat (`acknowledge` is
    called for each line that ran). Notes stop at the first line that has no
    named control behind it: from there on the model does the rest."""

    def __init__(self, request: str, where: str, browser: bool = False):
        self.request, self.where, self.browser = request, where, browser
        self.steps: list[Step] = []
        self.cut = False
        self.usable = plain(request, 512) and not any(SENSITIVE_FIELD.search(r) for r in readings(request))
        self._table: ElementTable | None = None
        self._open = False  # the last step still waits for the screen after it

    def acknowledge(self, cmd: Command, hit: dict | None = None, table: ElementTable | None = None) -> None:
        if not self.usable or self.cut or cmd.verb not in MUTATING:
            return
        self._screen(table)
        if self.browser and not self.steps:
            self.where = "" if cmd.verb == "open" else site(table)
        step = self._step(cmd, hit, table) if len(self.steps) < MAX_STEPS else None
        if step is None:
            self.cut = True
            return
        self.steps.append(step)
        self._open = True

    def _screen(self, table: ElementTable | None) -> None:
        """A newer look at the screen: what did the last step before it change?"""
        if table is None or table is self._table:
            return
        if self._open and self._table is not None and signature(table) != signature(self._table):
            self.steps[-1] = replace(self.steps[-1], changed=True)
        self._table, self._open = table, False

    def _step(self, cmd: Command, hit: dict | None, table: ElementTable | None) -> Step | None:
        if "dictation_id" in cmd.args:
            return None
        if cmd.verb == "open":
            what = cmd.args["text"]
            if self.where == OWN_DESKTOP and app_name(what):
                return Step("open", APP, text=what)
            return self._address(what)
        if cmd.verb == "press":
            keys = "+".join(cmd.args["keys"])
            # Keys go to what has the focus: known only right after acting on a control.
            known = self.steps and self.steps[-1].action in ("type", "focus", "press", "key")
            return Step("key", text=keys) if known and keys in KEYS else None
        if cmd.verb == "scroll" and table is not None:
            return Step("scroll", text=f"{cmd.args['dx'] / table.width:.2f} {cmd.args['dy'] / table.height:.2f}")
        el, action = command_element(cmd), cmd.verb.removeprefix("el_")
        if cmd.verb == "click" and cmd.args["button"] == "left" and cmd.args["count"] == 1:
            el, action = hit, "press"
        if not el or table is None or action not in ("press", "focus", "type") or el["role"] not in ACTIONABLE:
            return None
        label = element_name(el)
        if element_dialog(el) or not plain(label, 200) or only(table, el["role"], label) is None:
            return None
        if action != "type":
            state = el.get("value") if action == "press" else ""
            state = state if state in STATES else ""
            if el["role"] in CHECKBOXES and not state:
                return None  # on or off cannot be told here, so the model has to look each time
            return Step(action, el["role"], label, text=state)
        # Only the user's own words, by their place in the request. Never a copy of what was typed.
        words = span_of(self.request, cmd.args["text"])
        return Step("type", el["role"], label, words) if words and not private(el) else None

    def _address(self, url: str) -> Step | None:
        parts = address(url)
        if parts is None:
            return None
        query = []
        for key, value in parse_qsl(parts[1], keep_blank_values=True):
            span = span_of(self.request, value)
            if span is None or not re.fullmatch(r"[\w.-]{1,20}", key):
                return None  # what follows a "?" can be private: only the user's own words are kept
            query.append((key, *span))
        return Step("open", text=parts[0], query=tuple(query))

    def result(self, summary: str, latest: ElementTable | None, tokens: int) -> Learned | None:
        """What the finished task leaves, when repeating it is worth it."""
        self._screen(latest)
        if not self.usable or not self.steps:
            return None
        ends = "rest" if self.cut else "answer" if self._answers(summary) else ""
        if ends == "rest" and len(self.steps) < 2:
            return None
        return Learned(self.request, self.where, tuple(self.steps), ends, tokens)

    def _answers(self, summary: str) -> bool:
        """Does the user want to be told something? Then a model has to read the screen each time."""
        if _QUESTION.search(self.request):
            return True
        known = f"{self.request} {' '.join(s.label for s in self.steps)}".casefold()
        if any(n not in known for n in re.findall(r"\d+", summary)):
            return True
        page = " ".join(_same(self._table.page.text)) if self._table is not None and self._table.page else ""
        ws = _same(summary)
        runs = (" ".join(ws[i : i + 3]) for i in range(len(ws) - 2))
        return any(r in page and r not in " ".join(_same(known)) for r in runs)


class Store:
    """learned.json: one file, readable only by the user, replaced whole on every change."""

    def __init__(self, folder: str | Path):
        self.path = Path(folder).expanduser() / FILE_NAME

    def settings(self) -> dict:
        """on: replay and offer at all. auto: keep without asking, only once the user turned it on."""
        data = self._data()
        return {"on": data.get("on") is not False, "auto": data.get("auto") is True}

    def _data(self) -> dict:
        try:
            data = json.loads(self.path.read_text("utf-8"))
        except FileNotFoundError:
            return {}
        except (OSError, ValueError):
            raise LearnedError(f"{self.path} cannot be read. Fix or delete it to go on learning.") from None
        return data if isinstance(data, dict) else {}

    def load(self) -> tuple[bool, list[Learned]]:
        """(is learning on, what it learned). What went unused too long is left out."""
        data = self._data()
        out, now = [], time.time()
        rows = data.get("learned")
        for row in rows if isinstance(rows, list) else []:
            try:
                one = Learned.read(row)
            except (ValueError, TypeError, KeyError, AttributeError):
                continue  # damaged or from a newer version: not replayed
            if now - max(one.kept, one.used) <= UNUSED_S:
                out.append(one)
        return data.get("on") is not False, out

    def save(self, on: bool, rows: list[Learned], auto: bool | None = None) -> None:
        auto = self.settings()["auto"] if auto is None else auto
        rows = sorted(rows, key=lambda r: max(r.kept, r.used), reverse=True)[:MAX_LEARNED]
        text = json.dumps(
            {"version": 1, "on": on, "auto": auto, "learned": [r.payload() for r in rows]}, indent=1, ensure_ascii=False
        )
        tmp = ""
        try:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            fd, tmp = tempfile.mkstemp(dir=self.path.parent, prefix=".learned-", suffix=".tmp")  # mode 0600
            with os.fdopen(fd, "w", encoding="utf-8") as f:
                f.write(text)
            os.replace(tmp, self.path)
        except OSError as exc:
            Path(tmp).unlink(missing_ok=True) if tmp else None
            raise LearnedError(f"Could not write {self.path}: {exc.strerror or 'write failed'}.") from None

    def find(self, request: str, where: str) -> tuple[Learned, tuple[Bound, ...]] | None:
        """The kept request this one repeats, here. The same words win over other words in their places."""
        _, rows = self.load()
        # What starts by opening a web address was learned in the browser, where its controls are.
        here = (where,) if where == OWN_DESKTOP else ("", where)
        fits = [(r, b) for r in rows if r.where in here and (b := r.fit(request)) is not None]
        fits.sort(key=lambda x: _same(x[0].request) != _same(request))
        return fits[0] if fits else None

    def keep(self, one: Learned) -> None:
        on, rows = self.load()
        rows = [r for r in rows if (_same(r.request), r.where) != (_same(one.request), one.where)]
        self.save(on, [replace(one, kept=time.time()), *rows])

    def change(self, ident=None, *, on: bool | None = None, auto: bool | None = None, name=None, remove=False) -> None:
        """Change one entry, or with no `ident` the switches for all of it."""
        all_on, rows = self.load()
        if ident is None:
            return self.save(all_on if on is None else on, rows, auto)
        old = next((r for r in rows if r.id == ident), None)
        if old is None:
            raise LearnedError("That one is no longer there.")
        if name is not None and name and not plain(name, 80):
            raise LearnedError("A name is one line of at most 80 characters.")
        new = replace(old, on=old.on if on is None else on, name=old.name if name is None else name.strip())
        self.save(all_on, [r if r.id != ident else new for r in rows if not (remove and r.id == ident)])

    def ran(self, one: Learned, clean: bool, tokens: int, better: Learned | None = None) -> None:
        """A replay ended. clean: it went as last time. better: the steps that
        worked instead, after the model took over."""
        on, rows = self.load()
        now = time.time()
        for i, r in enumerate(rows):
            if r.id != one.id:
                continue
            fails = 0 if clean else r.fails + 1
            if fails >= MAX_FAILS:
                del rows[i]
                break
            r = replace(
                r, used=now, uses=r.uses + clean, fails=fails, saved=r.saved + max(0, r.tokens - tokens) * clean
            )
            if better is not None:
                r = replace(r, request=better.request, where=better.where, steps=better.steps, ends=better.ends)
            rows[i] = r
            break
        self.save(on, rows)
