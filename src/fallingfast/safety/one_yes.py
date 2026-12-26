"""One yes covers the Book presses of a job.

60 orders asked 60 times whether to press the same Book button. A yes to it now
holds for that button, on that site or in that app, until the task ends. Nothing
else is covered: sending, paying, deleting and signing ask each time, and so does
a Book button that names a price, sits in a dialog, or would book a form that
holds exactly what was booked already.
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field

from ..commands import Command, command_element, element_dialog, element_name, element_names, element_role
from ..decide.local import BOOKS, IN_YOUR_NAME, normalize, risky, words_of

NOTE = "Yes counts for this button until the task is done"
FIELDS = {"textfield", "textarea", "searchfield", "field", "combobox", "select", "popupbutton"}


def books_only(cmd: Command) -> str:
    """The button's name when booking is all that it is known to do, else ""."""
    el = command_element(cmd)
    if cmd.verb != "el_press" or el is None or element_role(el) != "button" or element_dialog(el):
        return ""
    names = element_names(el)
    if isinstance(ident := el.get("id"), str):
        names.append(words_of(ident))
    name = " ".join(normalize(element_name(el)).split())
    if not name or not BOOKS.search(name) or any(risky(n) or IN_YOUR_NAME.search(normalize(n)) for n in names):
        return ""
    return name


def form_of(elements: Sequence[dict], typed: Sequence[str]) -> tuple | None:
    """What is about to be booked: what the fields hold and what was typed since
    the last booking. None when neither says anything (a list of Book buttons)."""
    held = [(element_name(el), str(el["value"])) for el in elements if element_role(el) in FIELDS and el.get("value")]
    return (*held, *typed) or None


@dataclass
class OneYes:
    """The yeses of one task."""

    given: set[tuple] = field(default_factory=set)
    booked: set[tuple] = field(default_factory=set)
    typed: list[str] = field(default_factory=list)  # since the last booking

    def covers(self, key: tuple, form: tuple | None) -> bool:
        return key in self.given and (form is None or (key, form) not in self.booked)

    def ran(self, key: tuple, form: tuple | None) -> None:
        self.given.add(key)
        if form is not None:
            self.booked.add((key, form))
        self.typed.clear()
