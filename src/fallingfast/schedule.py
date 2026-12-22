"""Requests that wait for a time or for something on screen: what the words mean,
and the file that keeps them. No model reads either.

    remind me in 20 minutes to call Ana        a message, nothing else
    at 17:30 run workflow report               the request, submitted then
    every weekday at 9 run workflow report
    tell me when "Build passed" appears        (is gone, this changes)
    what is scheduled / cancel reminder 2

The grammar is strict on purpose: the time comes first and an order follows
it, or the request starts with "remind me" or "tell me when". "book a table
at 17:30" only mentions a time and is an ordinary request, as is anything
else that does not fit. server/scheduler.py runs what is kept here.
"""

from __future__ import annotations

import json
import os
import re
import sys
import tempfile
import time
from dataclasses import asdict, dataclass
from datetime import datetime, timedelta
from pathlib import Path

from .commands import MAX_TYPE_CHARS
from .instant import parse_number

MAX_ENTRIES = 20
LATE_S = 10 * 60  # a request is not run later than this: it is reported as missed
MAX_AHEAD_S = 366 * 86400
FILE_NAME = "schedule.json"

DAYS = ("monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday")

_POLITE = re.compile(r"^(?:please\s+|(?:hey\s+)?(?:fallingfast|falling\s+fast)[,\s]+|(?:can|could) you\s+)+", re.I)
_PLEASE = re.compile(r",?\s+please$", re.I)
_UNIT_S = {"sec": 1, "second": 1, "min": 60, "minute": 60, "hour": 3600, "day": 86400}
_UNIT = r"(?:seconds?|secs?|minutes?|mins?|hours?|days?)"
_WORD = (
    r"(?:one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|"
    r"seventeen|eighteen|nineteen|twenty|thirty|forty|fifty|sixty|ninety)"
)
_AMOUNT = rf"(?:\d{{1,4}}|half an?|an?|{_WORD}(?:[ -]{_WORD})?)"
_SPAN = rf"{_AMOUNT} {_UNIT}(?: and (?:a half|{_AMOUNT} {_UNIT}))?"
_HOUR = r"(?:\d{1,2}|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve)"
_AMPM = r"(?:\s?(?:a\.m\.|p\.m\.|am\b|pm\b|a\.m\b|p\.m\b))"
_CLOCK = rf"(?:noon|midday|midnight|(?:(?:half|quarter) (?:past|to) )?{_HOUR}(?:[:. ]\d\d)?{_AMPM}?(?: o'?clock)?)"
_PART = r"(?:morning|afternoon|evening|night)"
_EVERY = rf"(?:every (?:day|weekday|morning|evening|{'|'.join(DAYS)})|daily)"
_WHEN = (
    rf"(?:in (?P<span>{_SPAN})"
    rf"|(?P<hourly>every hour|hourly)"
    rf"|(?:(?P<every>{_EVERY}) |(?P<day>today|tomorrow)(?: (?P<part>{_PART}))? |(?P<tonight>tonight) )?"
    rf"at (?P<clock>{_CLOCK})(?: (?:in the |at )(?P<part_after>{_PART}))?(?: (?P<day_after>today|tomorrow|tonight))?"
    rf"|(?P<day_first>tomorrow)(?: (?P<part_first>{_PART}))? at (?P<clock_first>{_CLOCK}))(?![\w:])"
)
_REMIND = r"remind me(?: (?:to|that|about))?"

_LEADING = re.compile(rf"^{_WHEN},?\s+(?:then\s+)?(?P<rest>\S.*)$", re.I)
_REMIND_TIME = re.compile(rf"^remind me {_WHEN}(?:,?\s+(?:(?:to|that|about)\s+)?(?P<rest>\S.*))?$", re.I)
_REMIND_LAST = re.compile(rf"^remind me (?:to|that|about) (?P<rest>.+?),? {_WHEN}$", re.I)
_REMINDER = re.compile(rf"^{_REMIND}(?:\s+(?P<message>\S.*))?$", re.I)
# What may follow a leading time: an order. "in 5 minutes of the video" has none.
_ORDER = re.compile(
    r"^(?:add|back up|backup|book|call|check|clear|click|close|copy|create|delete|download|email|empty|export|find|"
    r"double click|go|join|launch|list|lock|look|make|message|move|mute|open|order|pause|play|post|press|print|quit|"
    r"read|refresh|reload|remind me|reply|run|save|scroll|search|send|set|show|shut|start|stop|switch|sync|tell|turn|type|"
    r"undo|unmute|update|upload|write|zoom)\b",
    re.I,
)
# Repeats this does not do: said so, rather than run once now as an ordinary request.
_TOO_OFTEN = re.compile(
    rf"^(?:remind me )?every (?:(?:{_AMOUNT} )?(?:seconds?|secs?|minutes?|mins?)|{_AMOUNT} (?:hours?|days?))"
    rf"(?:,? (?:to |{_ORDER.pattern[1:]}))",
    re.I,
)

_WHEN_SEEN = r"(?:tell me|let me know) when "
_CHANGES = re.compile(rf"^{_WHEN_SEEN}(?:this|the screen|the page|the window|something) changes$", re.I)
_SEEN = re.compile(
    rf"^{_WHEN_SEEN}(?:the (?:words?|text) )?(?P<words>.+?) "
    r"(?:(?P<appear>appears?|shows? up|(?:is|are) on (?:the |my )?screen)"
    r"|(?P<gone>(?:is|are) gone|disappears?|goes away))$",
    re.I,
)
# Unquoted words that describe a thing instead of naming what is written need a model.
_DESCRIBES = re.compile(
    r"^(?:a|an|the|my|this|that|these|those|it|its|his|her|their|our|your|he|she|they|there|someone|somebody)\b"
    r"|\b(?:from|on|in|of|and|or|with|for|to|at|by)\b",
    re.I,
)

_LIST = re.compile(
    r"^(?:what(?:'s| is) scheduled|what have i scheduled|what are you (?:watching|waiting for)"
    r"|(?P<only_if_any>(?:what reminders do i have|(?:list|show)(?: me)?(?: my| the| all(?: my)?)? "
    r"(?:reminders|scheduled (?:requests|tasks)|watches))))$",
    re.I,
)
_CANCEL = re.compile(
    r"^(?:(?P<stop_watching>stop watching)"
    r"|cancel (?P<everything>everything (?:that is |that's )?scheduled|all scheduled (?:requests|tasks))"
    r"|cancel (?P<all>all )?(?:(?:the|my|that) )?"
    r"(?P<kind>reminders?|scheduled (?:requests?|tasks?)|watch(?:es)?)"
    rf"(?: (?:number )?(?P<number>\d{{1,6}}|{_WORD}))?(?: (?:to|about|for) (?P<about>.+))?)$",
    re.I,
)


@dataclass(frozen=True)
class Phrase:
    """What a request asks of the schedule."""

    kind: str  # remind | run | watch | list | cancel | refuse
    text: str = ""  # the message, the request, the watched words; refuse: why
    due: float = 0.0  # unix time of the first run
    at: str = ""  # local wall time "YYYY-MM-DDTHH:MM"; empty: `due` counts, on the monotonic clock
    repeat: str = ""  # hour | day | weekdays | monday ... sunday
    what: str = ""  # watch: appear | gone | change; cancel: remind | run | watch | all
    number: int = 0  # cancel: which entry
    every: bool = False  # cancel: all of that kind
    only_if_any: bool = False  # list: an ordinary request while nothing is kept


def stamp(local: datetime) -> float:
    """The unix time of a local wall time. A time the clocks skip in spring
    comes out an hour later; one they repeat in autumn, the first time."""
    return local.timestamp()


def _amount(text: str) -> float | None:
    if text in ("a", "an"):
        return 1
    if text.startswith("half"):
        return 0.5
    n = parse_number(text)
    return None if n is None else float(n)


def _span(text: str) -> float | None:
    """Seconds in "20 minutes", "an hour and a half", "1 hour and 30 minutes"."""
    total = 0.0
    unit = 0
    for part in text.split(" and "):
        if part == "a half":
            total += unit / 2
            continue
        amount, _, name = part.rpartition(" ")
        unit = _UNIT_S[name.rstrip("s")]
        n = _amount(amount)
        if n is None:
            return None
        total += n * unit
    return total if 0 < total <= MAX_AHEAD_S else None


def _clock(text: str, part: str) -> list[tuple[int, int]] | None:
    """The (hour, minute) readings of a written time. Two when nothing says
    morning or evening: "at 9" is whichever comes next."""
    if text in ("noon", "midday"):
        return [(12, 0)]
    if text == "midnight":
        return [(0, 0)]
    m = re.match(rf"^(?:(half|quarter) (past|to) )?({_HOUR})(?:[:. ](\d\d))?({_AMPM})?", text)
    fraction, way, raw, minutes, ampm = m.groups()
    hour = int(raw) if raw.isdigit() else int(parse_number(raw))
    minute = int(minutes or 0)
    if fraction:
        if minutes or not 1 <= hour <= 12:
            return None
        minute = 30 if fraction == "half" else 15
        if way == "to":
            hour, minute = (hour - 1) or 12, 60 - minute
    if hour > 23 or minute > 59:
        return None
    ampm = (ampm or "").strip()[:1]
    if not ampm and 1 <= hour <= 12:
        if part in ("night", "tonight"):
            ampm = "a" if hour == 12 or hour <= 4 else "p"  # "12 at night" is midnight
        elif part in ("afternoon", "evening"):
            ampm = "p"
        elif part == "morning":
            ampm = "a"
    if ampm:
        if not 1 <= hour <= 12:
            return None
        return [(hour % 12 + (12 if ampm == "p" else 0), minute)]
    if 1 <= hour <= 11 and not (raw.isdigit() and raw.startswith("0")):
        return [(hour, minute), ((hour + 12) % 24, minute)]
    return [(hour, minute)]


def next_repeat(at: datetime, repeat: str, now: float) -> datetime:
    """The first day after `at` with its wall time that `repeat` names and that is still to come."""
    day = at
    while True:
        day += timedelta(days=1)
        named = repeat == "day" or (repeat == "weekdays" and day.weekday() < 5) or repeat == DAYS[day.weekday()]
        if named and stamp(day) > now:
            return day


def _when(m: re.Match, now: float) -> dict | str | None:
    """The time fields of a match of _WHEN: Phrase keywords, a sentence saying
    why it cannot be, or None for an ordinary request."""
    if m["span"]:
        seconds = _span(m["span"].lower())
        return None if seconds is None else {"due": now + seconds}
    if m["hourly"]:
        return {"due": now + 3600, "repeat": "hour"}
    every = (m["every"] or "").lower()
    day = (m["day"] or m["day_after"] or m["day_first"] or m["tonight"] or "").lower()
    part = m["part"] or m["part_after"] or m["part_first"] or ("tonight" if day == "tonight" else "")
    if every.endswith(("morning", "evening")):
        part = every.split()[-1]
    readings = _clock((m["clock"] or m["clock_first"]).lower(), part.lower())
    if readings is None:
        return None
    today = datetime.fromtimestamp(now).replace(second=0, microsecond=0)
    if every:
        name = every.removeprefix("every ")
        repeat = {"weekday": "weekdays", "morning": "day", "evening": "day", "daily": "day"}.get(name, name)
        hour, minute = readings[0]
        # From yesterday: today counts when its time is still to come.
        first = next_repeat(today.replace(hour=hour, minute=minute) - timedelta(days=1), repeat, now)
        return {"due": stamp(first), "at": first.isoformat(timespec="minutes"), "repeat": repeat}
    if day == "tomorrow":
        days, readings = (1,), readings[:1]
    elif day == "today" or (day == "tonight" and readings[0][0] >= 5):  # smaller hours: the coming night
        days = (0,)
    else:
        days = (0, 1)
    times = [(today + timedelta(days=d)).replace(hour=h, minute=mi) for d in days for h, mi in readings]
    times = sorted(t for t in times if stamp(t) > now)
    if not times:
        return "That time has passed today."
    return {"due": stamp(times[0]), "at": times[0].isoformat(timespec="minutes")}


def _watch(request: str) -> Phrase | None:
    if _CHANGES.match(request):
        return Phrase("watch", what="change")
    if not (m := _SEEN.match(request)):
        return None
    words = m["words"].strip()
    quoted = len(words) >= 3 and (words[0], words[-1]) in {('"', '"'), ("'", "'"), ("“", "”")}
    if quoted:
        words = words[1:-1].strip()
    elif len(words.split()) > 4 or _DESCRIBES.search(words):
        return None  # "tell me when the download is done": the model reads the screen
    return Phrase("watch", words, what="appear" if m["appear"] else "gone") if words else None


def _timed(request: str, now: float) -> Phrase | None:
    if _TOO_OFTEN.match(request):
        return Phrase("refuse", "Repeats are every hour, every day, every weekday or on a named day.")
    remind = rest = None
    if m := _REMIND_TIME.match(request):
        remind = m["rest"] or ""
    elif m := _REMIND_LAST.match(request):
        remind = m["rest"]
    elif m := _LEADING.match(request):
        rest = m["rest"]
        if not _ORDER.match(rest):
            return None
        if asked := _REMINDER.match(rest):
            remind = asked["message"] or ""
    else:
        return None
    # "in 2 hours and 3 weeks": more of the time than was read is not a message.
    if (remind or "").lower().startswith("and "):
        return None
    when = _when(m, now)
    if when is None:
        return None
    if isinstance(when, str):
        return Phrase("refuse", when)
    if remind is not None:
        return Phrase("remind", remind.strip(), **when)
    return Phrase("run", rest.strip(), **when)


def parse(text: str, now: float | None = None) -> Phrase | None:
    """What `text` asks of the schedule, or None: an ordinary request."""
    if not isinstance(text, str) or len(text) > 2 * MAX_TYPE_CHARS or "\n" in text.strip():
        return None
    request = " ".join(text.split())
    polite = _POLITE.match(request)
    asking = bool(polite) and "you" in polite[0].lower()
    request = request[polite.end() :] if polite else request
    question = request.endswith("?")
    request = _PLEASE.sub("", request.rstrip(".!? ")).rstrip(".!, ")
    if m := _LIST.match(request):
        return Phrase("list", only_if_any=bool(m["only_if_any"]))
    if question and not asking:
        return None
    if m := _CANCEL.match(request):
        kind = (m["kind"] or "").lower()
        what = "watch" if m["stop_watching"] or "watch" in kind else "remind" if "reminder" in kind else "run"
        if m["everything"]:
            what = "all"
        number = 0
        if m["number"]:
            number = int(_amount(m["number"].lower()) or -1)
        every = bool(m["stop_watching"] or m["everything"] or m["all"])
        return Phrase("cancel", (m["about"] or "").strip(), what=what, number=number, every=every)
    phrase = _watch(request) or _timed(request, time.time() if now is None else now)
    if phrase is not None and len(phrase.text) > MAX_TYPE_CHARS:
        return Phrase("refuse", "That request is too long to keep.")
    return phrase


@dataclass
class Entry:
    """One kept request."""

    id: int
    kind: str  # remind | run | watch
    text: str
    due: float = 0.0  # unix time of the next run; a watch: when it was asked
    at: str = ""  # as Phrase.at
    repeat: str = ""
    what: str = ""  # watch: appear | gone | change
    ends: float = 0.0  # watch: unix time it gives up

    def time(self) -> float:
        return stamp(datetime.fromisoformat(self.at)) if self.at else self.due

    @classmethod
    def read(cls, row: dict) -> Entry:
        entry = cls(**row)
        texts = (entry.kind, entry.text, entry.at, entry.repeat, entry.what)
        if (
            type(entry.id) is not int
            or entry.kind not in ("remind", "run", "watch")
            or not all(isinstance(v, str) for v in texts)
            or len(entry.text) > MAX_TYPE_CHARS
            or entry.repeat not in ("", "hour", "day", "weekdays", *DAYS)
        ):
            raise ValueError("not an entry")
        entry.due, entry.ends = float(entry.due), float(entry.ends)
        entry.time()
        return entry


class ScheduleError(ValueError):
    """The message is for the user."""


class Store:
    """data_dir/schedule.json, readable only by the user: what is kept, and
    what is still to be told."""

    def __init__(self, data_dir: str | Path):
        self.path = Path(data_dir).expanduser() / FILE_NAME

    def load(self) -> tuple[list[Entry], list[dict], int]:
        """(entries, untold notices, the last id given out)."""
        try:
            data = json.loads(self.path.read_text(encoding="utf-8"))
            rows, notices, last = data["entries"], data["notices"], int(data["last"])
        except FileNotFoundError:
            return [], [], 0
        except (OSError, ValueError, KeyError, TypeError):
            raise ScheduleError(f"Could not read {self.path}. Fix or delete it.") from None
        entries = []
        for row in rows:
            try:
                entries.append(Entry.read(row))
            except (ValueError, TypeError, KeyError, OverflowError, OSError):
                print(f"schedule: skipped a damaged entry in {self.path}", file=sys.stderr, flush=True)
        keys = {"id", "entry", "state", "text"}
        return entries, [n for n in notices if isinstance(n, dict) and set(n) == keys], last

    def save(self, entries: list[Entry], notices: list[dict], last: int) -> None:
        text = json.dumps(
            {"version": 1, "last": last, "entries": [asdict(e) for e in entries], "notices": notices[-MAX_ENTRIES:]},
            indent=1,
            ensure_ascii=False,
        )
        tmp = ""
        try:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            fd, tmp = tempfile.mkstemp(dir=self.path.parent, prefix=".schedule-", suffix=".tmp")  # mode 0600
            with os.fdopen(fd, "w", encoding="utf-8") as f:
                f.write(text)
            os.replace(tmp, self.path)
        except OSError as exc:
            if tmp:
                Path(tmp).unlink(missing_ok=True)
            raise ScheduleError(f"Could not write {self.path}: {exc.strerror or 'write failed'}.") from None
