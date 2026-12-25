"""Are the codes and numbers of an answer from a page the model really read?

A small model that ends on the wrong page can fill in what it was asked for:
a product code, a price, a date that no page said. Everything it was shown is
known here, so this costs no model call.
"""

from __future__ import annotations

import re

# A run of letters and digits with its inner marks: 1dfe412b8ac00530, 23.21, 555-0142, 2024-01-17.
TOKEN = re.compile(r"\w+(?:[.,:/@_-]\w+)*")
DATE = re.compile(r"\d{1,4}[-/.]\d{1,2}[-/.]\d{1,4}")


def _plain(text: str) -> str:
    return re.sub(r"(?<=\d),(?=\d{3})", "", text).casefold()


def _worth_checking(token: str) -> bool:
    """A number of three digits or more, or a word of five letters or more with
    two digits in it. Counts, steps and times of day are often worked out, and
    a date is often written another way than the page writes it."""
    digits = sum(c.isdigit() for c in token)
    if DATE.fullmatch(token) or re.fullmatch(r"\d{1,2}:\d\d(?:am|pm)?", token):
        return False
    return digits >= 3 or (digits >= 2 and len(token) >= 5)


def unseen(answer: str, seen: list[str]) -> list[str]:
    """What the answer names that is in none of the texts the model was given."""
    known = _plain("\n".join(seen))
    # Whole tokens only: 192 is not on a page that says 1926. A number may be
    # written shorter than the page has it (41.5 for 41.50).
    tokens = set(TOKEN.findall(known))
    parts = {p for t in tokens for p in re.split(r"[.,:/@_-]", t)}
    numbers = {float(t) for t in tokens | parts if re.fullmatch(r"\d+(?:\.\d+)?", t)}
    # A number with its unit written against it: 514m, 1686ft.
    numbers |= {float(m[1]) for t in tokens if (m := re.fullmatch(r"(\d+(?:\.\d+)?)[a-z²³]{1,4}", t))}
    out = []
    for token in TOKEN.findall(_plain(answer)):
        if not _worth_checking(token) or token in tokens or token in parts:
            continue
        if re.fullmatch(r"\d+(?:\.\d+)?", token) and float(token) in numbers:
            continue
        if len(token) >= 6 and not token.replace(".", "").isdigit() and token in known:
            continue  # part of a longer code or address
        out.append(token)
    return list(dict.fromkeys(out))
