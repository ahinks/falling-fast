"""A form that came back empty.

Some sites hand a form back without its values when one of them was wrong ("sold
out, choose another colour"). Small models then filled in that one field only and
pressed the button again: a wasted turn, and one more question when the same
single word had been sent before.
"""

from __future__ import annotations

from ..commands import Command, command_element, element_name, element_role
from .repeat import secret

TEXT = {"textfield", "textarea", "searchfield", "field"}
FEWEST = 2  # one box that clears is a search or a chat
SENDS = {"el_press", "key", "click"}
HINT = (
    "The form on this page is empty again after your press. If it was not accepted, fill in every field again, "
    "not only the one that changes."
)


class Emptied:
    """What was typed into the form of one page, until it is seen empty."""

    def __init__(self) -> None:
        self.url, self.names, self.sent = "", set(), False

    def ran(self, cmd: Command, url: str) -> None:
        el = command_element(cmd)
        if cmd.verb == "el_type" and el is not None and cmd.args["text"]:
            if url != self.url:
                self.url, self.names = url, set()
            if element_role(el) in TEXT and not secret(el):
                self.names.add(element_name(el))
            self.sent = False
        elif cmd.verb in SENDS:
            self.sent = True

    def look(self, table) -> str:
        """The hint, once, when the page shows the same form without what was typed."""
        if not self.names:
            return ""
        if table is None or table.page is None or table.page.url != self.url:
            self.names = set()
            return ""
        if not self.sent or len(self.names) < FEWEST:
            return ""
        there = [el for el in table.elements.values() if element_role(el) in TEXT and element_name(el) in self.names]
        if {element_name(el) for el in there} != self.names or any(el.get("value") for el in there):
            return ""
        self.names = set()
        return HINT
