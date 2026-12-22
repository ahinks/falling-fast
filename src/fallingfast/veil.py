"""Keys and card numbers an app shows in plain text, kept from the model.

A password box shows dots already, and whole apps can be hidden (PROTOCOL.md,
clients). This is for the rest: an API key on a settings page, a card number in
a shop app. What the app says about its controls tells where they are, so the
text the model reads is masked and the same boxes are painted over in the
picture, before either leaves this computer.

Only what surely looks like a secret counts: known key shapes, a value right
after a word such as "password", and card numbers whose check digit fits. A
secret the app does not list as text, or one inside a large text area, is not
found: painting over a whole document would hide the user's work.
"""

from __future__ import annotations

import re
from io import BytesIO

from PIL import Image, ImageDraw

from .commands import element_name

MASK = "[hidden]"
MAX_SHARE = 0.25  # of the picture: a larger control is a document, not a field
TEXTS = ("title", "label", "placeholder", "value", "help")

_KEYS = re.compile(
    r"\b(?:"
    r"[spr]k[-_](?=[\w-]{0,200}\d)[\w-]{16,}"  # OpenAI, Anthropic, OpenRouter, Stripe
    r"|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_\w{20,}|glpat-[\w-]{16,}"
    r"|xox[abposr]-[A-Za-z0-9-]{10,}"
    r"|AIza[\w-]{30,}|AKIA[0-9A-Z]{16}\b|gsk_[A-Za-z0-9]{20,}|hf_[A-Za-z0-9]{20,}"
    r"|eyJ[\w-]{8,}\.[\w-]{4,}\.[\w-]{4,}"
    r")"
)
_NAMED = re.compile(
    r"(\b(?:pass(?:word|wort|code|phrase)|secret|api[ _-]?key|access[ _-]?token|auth[ _-]?token|private[ _-]?key)"
    r"\"?\s*[:=]\s*\"?)(?=[^\s\"]{0,200}\d)[^\s\"]{8,}",
    re.I,
)
_CARD = re.compile(r"(?<![\w.,-])[2-6]\d{3}(?:[ -]?\d{2,6}){2,4}(?![\w-]|[.,]\d)")


def _is_card(text: str) -> bool:
    digits = [int(c) for c in text if c.isdigit()]
    if not 14 <= len(digits) <= 19:
        return False
    twice = [d * 2 - 9 * (d > 4) for d in digits[-2::-2]]
    return (sum(digits[-1::-2]) + sum(twice)) % 10 == 0


def mask(text: str) -> str:
    """`text` with every key and card number replaced."""
    if len(text) < 12:
        return text
    text = _KEYS.sub(MASK, text)
    text = _NAMED.sub(lambda m: m[1] + MASK, text)
    return _CARD.sub(lambda m: MASK if _is_card(m[0]) else m[0], text)


def value(el: dict) -> str:
    """What a control holds. One called "API key" or "Password" that shows it in
    plain text hides all of it, whatever its shape."""
    v = el.get("value") or ""
    named = _NAMED.search(f"{element_name(el)}: {v}") if v and v != element_name(el) else None
    return MASK if named and named.end(1) >= len(element_name(el)) + 2 else mask(v)


def boxes(table) -> list[tuple[int, int, int, int]]:
    """Where the picture of this table shows one: x, y, w, h."""
    most = MAX_SHARE * table.width * table.height
    return [
        (el["x"], el["y"], el["w"], el["h"])
        for el in table.elements.values()
        if el["w"] * el["h"] <= most
        and (value(el) != (el.get("value") or "") or any(mask(el[k]) != el[k] for k in TEXTS if el.get(k)))
    ]


def paint(jpeg: bytes, where: list[tuple[int, int, int, int]]) -> bytes:
    """The picture with those boxes covered."""
    with Image.open(BytesIO(jpeg), formats=["JPEG"]) as im:
        im = im.convert("RGB")
    draw = ImageDraw.Draw(im)
    for x, y, w, h in where:
        draw.rectangle((x - 2, y - 2, x + w + 2, y + h + 2), fill="#777")
    out = BytesIO()
    im.save(out, "JPEG", quality=85)
    return out.getvalue()
