"""What model calls cost each day, and the daily limit that asks before more.

Only costs a provider reports are added up. There is no price table and no
estimate: a call whose provider names no price is counted as a call without
one, never as $0, and the question says how many there were. A provider that
reports no costs at all can therefore not trip the limit.

Costs are kept only while a limit is set, so the first day counts from then.
One small SQLite file in the data folder, so several sessions and brains share
the day's numbers. It holds dates, sums and counts: no prompts, no models.
"""

from __future__ import annotations

import sqlite3
import threading
from contextlib import closing
from dataclasses import dataclass
from datetime import date
from pathlib import Path

from .usage import _number

FILE_NAME = "spend.sqlite"


@dataclass(frozen=True)
class Day:
    usd: float = 0.0
    unpriced: int = 0  # calls whose provider reported no cost
    extra: float = 0.0  # what the person allowed beyond the limit today


class Ledger:
    def __init__(self, path: str | Path, today=date.today) -> None:
        self.path = Path(path).expanduser()
        self._today = today
        self._lock = threading.Lock()
        # Day -> [usd, unpriced] the file would not take (busy, or held by a
        # virus scanner on Windows). They go in with the next write.
        self._owed: dict[str, list] = {}

    @classmethod
    def in_data_dir(cls, data_dir: str | Path) -> Ledger:
        return cls(Path(data_dir) / FILE_NAME)

    def _open(self) -> sqlite3.Connection:
        self.path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
        self.path.touch(mode=0o600)
        db = sqlite3.connect(self.path, timeout=2.0)
        # Written after every model call: never wait for the disk. A power cut
        # can lose the last few calls, nothing else.
        db.execute("PRAGMA synchronous=OFF")
        db.execute(
            "CREATE TABLE IF NOT EXISTS days (day TEXT PRIMARY KEY, usd REAL NOT NULL DEFAULT 0, "
            "unpriced INTEGER NOT NULL DEFAULT 0, extra REAL NOT NULL DEFAULT 0)"
        )
        return db

    def _add(self, usd: float = 0.0, unpriced: int = 0) -> None:
        with self._lock:
            owed = self._owed.setdefault(self._today().isoformat(), [0.0, 0])
            owed[0] += usd
            owed[1] += unpriced
            self._settle()

    def _settle(self) -> None:
        """Write what is owed. Only what is surely in the file is forgotten."""
        if not self._owed:
            return
        with closing(self._open()) as db, db:
            db.executemany(
                "INSERT INTO days (day, usd, unpriced) VALUES (?, ?, ?) ON CONFLICT(day) DO UPDATE SET "
                "usd = usd + excluded.usd, unpriced = unpriced + excluded.unpriced",
                [(day, *sums) for day, sums in self._owed.items()],
            )
        self._owed.clear()

    def record(self, calls: int, cost_usd) -> None:
        """`calls` finished model calls that cost `cost_usd` together (None: not
        reported). A ledger that cannot be written never fails the task: the
        numbers are kept and go in with the next ones."""
        try:
            if _number(cost_usd) and 0 <= cost_usd < float("inf"):
                self._add(usd=float(cost_usd))
            else:
                self._add(unpriced=calls)
        except (OSError, sqlite3.Error):
            pass

    def allow_from(self, spent: float) -> None:
        """One more limit's worth from `spent`, what today's spend was when
        the person was asked. Set, not added: two sessions that ask at once and
        both hear Yes allow it once. A Yes given after midnight finds less than
        `spent` on the new day, so yesterday's spend is not carried over."""
        with self._lock:
            self._settle()
            with closing(self._open()) as db, db:
                db.execute(
                    "UPDATE days SET extra = MAX(extra, MIN(?, usd)) WHERE day = ?", (spent, self._today().isoformat())
                )

    def today(self) -> Day:
        day = self._today().isoformat()
        with self._lock:
            try:
                self._settle()
            except (OSError, sqlite3.Error):
                pass  # still counted below
            with closing(self._open()) as db:
                row = db.execute("SELECT usd, unpriced, extra FROM days WHERE day = ?", (day,)).fetchone()
            usd, unpriced, extra = row or (0.0, 0, 0.0)
            owed = self._owed.get(day, (0.0, 0))
        return Day(usd + owed[0], unpriced + owed[1], extra)


def dollars(usd: float) -> str:
    """Two decimals, more only for less than a cent."""
    return f"${usd:.2f}" if usd >= 0.01 or not usd else f"${usd:.4f}"


def question(day: Day, cap: float) -> str:
    """What the person is asked when the limit is reached."""
    spent = f"Falling Fast has spent {dollars(day.usd)} today and your daily limit is {dollars(cap)}."
    if day.unpriced:
        spent += f" {day.unpriced} more model call{'s' if day.unpriced != 1 else ''} reported no price."
    return f"{spent} Allow {dollars(cap)} more today?"


def reached(day: Day, cap: float) -> bool:
    return cap > 0 and day.usd >= cap + day.extra
