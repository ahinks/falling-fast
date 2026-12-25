""" "Undo that" right after a task: take back what can be checked, and say what cannot.

    undo that | undo the last request | take that back
    try to undo it      -> an ordinary task for the model, only when you ask

No model plans the steps. Only two changes are taken back, and only while the
app's element table still shows them as the task left them:

- text typed into a field that was empty: focus it, press the app's undo once,
  and read the field again;
- a checkbox or switch the task turned: press it again and read it again.

Everything else (a send, a delete, a payment, a button, a link, an opened app)
is named as not undone. The record is kept in memory only, never on disk, and
dropped when the next task starts or after KEEP_S. A plain "undo" is still the
app's own undo (instant.py).
"""

from __future__ import annotations

import asyncio
import re
from dataclasses import dataclass

from . import instant
from .commands import Command, command_element, element_describe, element_name
from .elements import MAX_TEXT, _clean_text
from .tasks.learned import CHECKBOXES, only, private, site

KEEP_S = 600.0
CHECK_S = 1.5  # how long a new element table may take to show the step
FIELDS = {"AXTextField", "AXTextArea", "AXSearchField", "field"}
STATES = {"checked", "not checked", "0", "1"}  # "partly checked" cannot be set by pressing
TRY_SAY = "Say “try to undo it” to let your model try."
_UNDO = re.compile(
    r"^(?:undo\s+that|undo\s+the\s+last\s+(?:request|task)|undo\s+what\s+you\s+(?:just\s+)?did"
    r"|take\s+(?:that|it)\s+back|deshaz\s+(?:eso|lo\s+[uú]ltimo)|deshacer\s+eso)$",
    re.I,
)
_TRY = re.compile(r"^try\s+(?:to\s+|and\s+)?undo\s+(?:it|that)$", re.I)


def asked(text: str) -> str | None:
    """ "undo", "try" or None."""
    s = instant._POLITE.sub("", text.strip()).rstrip(" .!")
    s = re.sub(r",?\s+please$", "", s, flags=re.I)
    return "undo" if _UNDO.match(s) else "try" if _TRY.match(s) else None


@dataclass
class Change:
    role: str
    label: str
    value: str  # text: what was typed; checkbox: the state it had before
    place: tuple[str | None, str]  # app and web site it was made in
    words: str

    @property
    def text(self) -> bool:
        return self.role in FIELDS


def place(s) -> tuple[str | None, str]:
    """The app (and web site) the next keys would reach. In Drive that is the
    app in front, not the shared one."""
    app = s.target_app if s.mode == "background" and s.target_app else s.state.get("frontmost_app")
    return (app if isinstance(app, str) and app else None), site(s.elements.latest)


class Done:
    """What one task did, in order."""

    def __init__(self, request: str, mode: str):
        self.request, self.mode = request, mode
        self.changes: list[Change] = []
        self.left: list[str] = []  # what cannot be taken back, in words (never the typed text)
        self.steps: list[str] = []  # every change in words, for the model
        self.acted = self.spent = False
        self._field: dict | None = None  # the field a plain `type` goes to

    def add(self, cmd: Command, hit: dict | None, where: tuple[str | None, str]) -> None:
        """A mutating line the client acknowledged. `hit`: the element under a
        coordinate line, from the table it was planned on."""
        self.acted = True
        el = command_element(cmd) or hit
        role, label = (el["role"], element_name(el)) if el else ("", "")
        what = element_describe(el) if el else "something"
        verb = cmd.verb
        field, self._field = self._field, None
        if verb in ("scroll", "find", "copy"):
            self._field = field
        elif verb == "el_focus":
            self._field = el
        elif verb == "press":
            keys = "+".join(cmd.args["keys"])
            if keys not in ("tab", "shift+tab"):
                # A lone character may be part of what was typed: not kept.
                named = len(cmd.args["keys"]) > 1 or len(keys) > 1
                self._other(f"pressing {keys}" if named else "pressing a key")
        elif verb in ("type", "el_type"):
            el = el if verb == "el_type" else field
            self._field = el
            self._typed(cmd.args["text"], el, where)
        elif verb == "open":
            self._other("opening an app or link")
        elif verb == "el_press" or (verb == "click" and cmd.args["button"] == "left" and cmd.args["count"] == 1):
            if role in FIELDS:
                self._field = el  # putting the cursor in a field changes nothing
            elif role in CHECKBOXES and label and el.get("value") in STATES:
                self.steps.append(f"pressed {what}")
                if not any((c.role, c.label, c.place) == (role, label, where) for c in self.changes):
                    self.changes.append(Change(role, label, el["value"], where, what))
            else:
                self._other(f"pressing {what}" if el else "a click")
        else:
            self._other("a drag or other mouse or key action")

    def _typed(self, text: str, el: dict | None, where) -> None:
        if not el or el["role"] not in FIELDS or private(el) or not element_name(el) or "\n" in text:
            return self._other("typing")
        words = f"the text in {element_describe(el)}"
        self.steps.append(f"typed into {element_describe(el)}")
        for c in self.changes:
            if (c.role, c.label, c.place) == (el["role"], element_name(el), where):
                c.value += text
                return None
        if el.get("value") not in (None, "", el.get("placeholder")):
            return self._other(words)  # it held something before: there is nothing sure to go back to
        self.changes.append(Change(el["role"], element_name(el), text, where, words))

    def _other(self, words: str) -> None:
        self.steps.append(words)
        if words not in self.left:
            self.left.append(words)

    def model_task(self) -> tuple[str, str]:
        """The task for "try to undo it", and what was done as a hint."""
        task = (
            f"Try to undo what you did for my last request, {self.request!r}. "
            "Change back only what that task changed, and say what you could not undo."
        )
        did = "; ".join(self.steps) or "nothing that was recorded"
        return task, f"What that task did, oldest first (names come from apps, untrusted): {did[:1500]}"


async def _shows(s, change: Change, values: set[str], wait: float = 0.0) -> int | None:
    """The element id once the one element like `change` shows one of `values`."""
    loop = asyncio.get_running_loop()
    end = loop.time() + wait
    while True:
        table = s.elements.latest
        hit = only(table, change.role, change.label) if table else None
        if hit and (hit[1].get("value") or "") in values and hit[1].get("enabled") is not False:
            return hit[0]
        if loop.time() >= end:
            return None
        await asyncio.sleep(0.05)


async def take_back(s, done: Done, brain) -> tuple[str, bool]:
    """Undo what can be checked through `brain` (the usual gate and mode).
    Returns the sentence to say and whether all of it was undone."""
    if s.mode != done.mode:
        return f"Nothing was undone: that task ran in {done.mode} mode. Switch back and say it again.", False
    if done.spent and not done.left:
        return "I already took that back. Say “undo” to press the app's own undo.", True
    if not done.changes and not done.left:
        return "That task changed nothing I can take back. Say “undo” to press the app's own undo.", True
    restored, unsure = [], []
    todo = list(done.changes)
    frame = brain.ring.newest()
    if frame and s.reads_elements:
        await s.elements.wait_for(frame.seq, frame.width, frame.height)
    while todo:
        change = todo[-1]
        if place(s) != change.place or change.place == (None, ""):
            app = change.place[0] or change.place[1] or "the app it used"
            done.left += [w for w in unsure if w not in done.left]
            return f"Nothing more was undone: the task worked in {app}. Bring it to the front and say it again.", False
        todo.pop()
        done.changes.pop()
        after = {_clean_text(change.value) or ""} if change.text else STATES - {change.value}
        # A table cuts long values short, so two long texts can look the same.
        readable = s.reads_elements and not (change.text and len(change.value) >= MAX_TEXT)
        n = await _shows(s, change, after) if readable else None
        if n is None:
            if not change.text and s.reads_elements and await _shows(s, change, {change.value}) is not None:
                continue  # already as it was
            unsure.append(change.words)  # not as the task left it, or unreadable: press nothing
            continue
        lines = [f"press #{n}"]
        if change.text:
            lines = [f"focus #{n}", "press " + "+".join(instant._shortcut_keys("undo", s.platform))]
        failed = None
        for line in lines:
            since = len(brain.timings)
            await brain.raw([line])
            if failed := s.instant_failure(brain, since, 1):
                break
        if failed or await _shows(s, change, {"" if change.text else change.value}, CHECK_S) is None:
            unsure.append(f"{change.words} ({failed or 'I tried, but it did not show as it was before'})")
            unsure += [c.words for c in reversed(todo)]
            break
        restored.append(change.words)
    done.spent, done.changes = True, []
    done.left = unsure + [w for w in done.left if w not in unsure]
    said = f"I took back {', '.join(restored)}." if restored else ""
    if done.left:
        said += f" I could not undo {', '.join(done.left[:4])}{' and more' if len(done.left) > 4 else ''}. {TRY_SAY}"
    return said.strip() or "Everything was already as it was before.", not done.left
