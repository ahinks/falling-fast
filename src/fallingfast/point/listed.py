"""Pointer steps the app's own list of controls answers, without a model.

`Click the "Apply" button` names a control the client has listed with its
place. When exactly one is called that, asking a pointer model where it is
only costs time, most of all on a busy computer. A step that says more than a
name ("the checkbox next to Ana") still goes to the pointer.
"""

from __future__ import annotations

import re

from ..commands import element_dialog, element_name, element_role
from ..elements import CONTENT_ROLES, ElementTable

_KINDS = {
    # A button that stays down is listed as a checkbox.
    "button": {"button", "menubutton", "popupbutton", "checkbox", "switch"},
    "icon": {"button", "menubutton", "popupbutton"},
    "link": {"link"},
    "tab": {"tab", "radiobutton"},
    "checkbox": {"checkbox"},
    "switch": {"checkbox", "switch", "button"},
    "toggle": {"checkbox", "switch", "button"},
    "radio button": {"radiobutton", "radio"},
    "menu item": {"menuitem"},
    "field": {"textfield", "textarea", "searchfield", "field", "combobox"},
    "box": {"textfield", "textarea", "searchfield", "field", "combobox"},
    "menu": {"popupbutton", "menubutton", "combobox", "menuitem"},
    "row": {"row", "cell"},
}
_KIND = "|".join(sorted(_KINDS, key=len, reverse=True))
_FIELDS = _KINDS["field"]
_STEP = re.compile(
    r"(?P<how>(?:left |double |right )?click|double-click|right-click|press|tap|select)(?: on)? (?:the )?"
    rf"(?:(?P<before>{_KIND})(?: (?:called|named|labell?ed|for))? )?"
    rf"(?:[\"“](?P<quoted>[^\"“”]+)[\"”]|(?P<plain>[^\"“”]+?))(?: (?P<after>{_KIND}))?"
    # Where it is says nothing new about the only control of that name.
    r"(?: (?:in the (?P<where>[^\"“”]+)|(?:on|at) the (?:left|right|top|bottom)(?: of the [a-z]+)?))?\.?",
    re.I,
)
NEAR_PX = 12  # how far beside a small control a pointer may land and still mean it


def _fold(name: str) -> str:
    return " ".join(name.split()).casefold()


def line_for(instruction: str, table: ElementTable | None) -> str | None:
    """The command line that does `instruction`, or None: ask the pointer."""
    if table is None or table.truncated:  # another one of that name may be missing
        return None
    m = _STEP.fullmatch(" ".join(instruction.split()))
    if m is None or (m["before"] and m["after"]):
        return None
    kind = _KINDS.get((m["before"] or m["after"] or "").lower())
    want = _fold(m["quoted"] or m["plain"])
    named = [
        (n, el, element_role(el))
        for n, el in table.elements.items()
        if _fold(element_name(el)) == want and element_role(el) not in CONTENT_ROLES
    ]
    named = [x for x in named if kind is None or x[2] in kind]
    if re.search(r"\b(?:dialog|pop-?up|window|sheet)\b", m["where"] or "", re.I):  # not the one behind it
        named = [x for x in named if element_dialog(x[1])]
    if len(named) != 1 or named[0][1].get("enabled") is False:
        return None
    n, el, role = named[0]
    how = m["how"].lower().replace("-", " ")
    if how in ("double click", "right click"):
        return f"{how} {_middle(el)}"
    return f"{'focus' if role in _FIELDS else 'press'} #{n}"


def _middle(el: dict) -> str:
    return f"{int(el['x'] + el['w'] / 2)} {int(el['y'] + el['h'] / 2)}"


def beside(instruction: str, x: int, y: int, table: ElementTable | None) -> tuple[int, int] | None:
    """Where a click at (x, y) was meant: the middle of the one checkbox or
    radio button right beside it, when the step names that kind and the click
    is on none. They are small, and their row or label takes the click."""
    words = instruction.lower()
    kind = next((k for k in ("checkbox", "radio button") if k in words), None)
    if table is None or kind is None:
        return None
    off = []
    for el in table.elements.values():
        if element_role(el) in _KINDS[kind]:
            dx = max(el["x"] - x, 0, x - (el["x"] + el["w"] - 1))
            dy = max(el["y"] - y, 0, y - (el["y"] + el["h"] - 1))
            if max(dx, dy) <= NEAR_PX:
                off.append((max(dx, dy), el))
    if len(off) != 1 or not off[0][0]:
        return None
    a, b = _middle(off[0][1]).split()
    return int(a), int(b)
