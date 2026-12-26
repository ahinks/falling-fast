"""The planner's line commands as a GBNF grammar, for model servers on this
computer that can hold a reply to one (providers/openai_compatible.py).

It offers what this turn's system prompt offers (prompt.system_prompt, same
arguments), and each line it allows is one commands.parse_line accepts. A
grammar cannot add or compare numbers, so these stay with the parser: a box
that runs past the edge, a line or arrow from a point to itself, ink whose
moves leave the screenshot, drawn text that asks for a password, and a link
longer than `open` takes. Code
points no alphabet has yet are not listed either.
"""

from __future__ import annotations

from functools import lru_cache

from .. import draw as ink
from ..act.keys import ALIASES, KEY_CODES, MODIFIER_FLAGS
from ..commands import (
    MAX_FIND_CHARS,
    MAX_ITEM_CHARS,
    MAX_LABEL_CHARS,
    MAX_POINT_CHARS,
    MAX_RESULT_CHARS,
    MAX_TYPE_CHARS,
    MAX_UNTIL_S,
    MAX_WAIT_MS,
    MIN_COPY_PX,
    NORM1000,
    Command,
    parse_line,
)
from ..elements import TICK_ROLES, has_a_field, takes_no_text
from ..platforms import resolve_platform

# One reply. The prompt asks for about 6 lines; a drawing by mouse takes one
# line per point (commands.MAX_STROKE_POINTS), so the desktop gets room.
MAX_LINES = 60
MAX_BROWSER_LINES = 12
# Repetitions llama.cpp takes in one `{m,n}`.
_REP = 2000

# What a line of text may not hold: controls, the curly double quotes (the
# parser turns them into plain ones) and, where the text must be printable,
# the spaces and marks str.isprintable refuses.
_CONTROL = r"\x00-\x1F\x7F\u201C-\u201E"
_UNSEEN = (
    r"\x80-\xA0\xAD\u0600-\u0605\u061C\u06DD\u070F\u0890\u0891\u08E2\u1680\u180E\u2000-\u200F\u2028-\u202F"
    r"\u205F-\u206F\u3000\uE000-\uF8FF\uFEFF\uFFF0-\uFFFF\U000E0000-\U0010FFFF"
)


def _digit(a: str, b: str) -> str:
    return f'"{a}"' if a == b else f"[{a}-{b}]"


def _fixed(a: str, b: str) -> list[str]:
    """Alternatives matching the digit strings a..b, which have one length."""
    n = len(a) - 1
    if not n:
        return [_digit(a, b)]
    rest = f"[0-9]{{{n}}}"
    if a[0] == b[0]:
        return [f'"{a[0]}" {_group(_fixed(a[1:], b[1:]))}']
    low, high, out = int(a[0]), int(b[0]), []
    if a[1:] != "0" * n:
        out.append(f'"{a[0]}" {_group(_fixed(a[1:], "9" * n))}')
        low += 1
    tail = None
    if b[1:] != "9" * n:
        tail = f'"{b[0]}" {_group(_fixed("0" * n, b[1:]))}'
        high -= 1
    if low <= high:
        out.append(f"{_digit(str(low), str(high))} {rest}")
    return out + ([tail] if tail else [])


def _group(alts: list[str]) -> str:
    return alts[0] if len(alts) == 1 else "(" + " | ".join(alts) + ")"


def number_range(low: int, high: int) -> str:
    """A GBNF expression for the whole numbers low..high (0 <= low <= high)."""
    alts = []
    for size in range(len(str(low)), len(str(high)) + 1):
        a = max(low, 10 ** (size - 1) if size > 1 else 0)
        b = min(high, 10**size - 1)
        alts += _fixed(str(a), str(b))
    return _group(alts)


def _lit(text: str) -> str:
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def _any(words) -> str:
    return "(" + " | ".join(_lit(w) for w in words) + ")"


def _repeat(rule: str, low: int, high: int) -> str:
    """`rule{low,high}` in steps the server takes."""
    out = [f"{rule}{{{low},{min(high, _REP)}}}"]
    for left in range(high - _REP, 0, -_REP):
        out.append(f"{rule}{{0,{min(left, _REP)}}}")
    return " ".join(out)


@lru_cache(maxsize=1)
def _keys() -> tuple[list[str], list[str], list[str]]:
    """(keys alone, keys after a modifier, modifiers), as parse_line reads them."""
    names = sorted({k for k in (*KEY_CODES, *ALIASES) if k.isascii()}, key=lambda k: (-len(k), k))
    alone = [k for k in names if isinstance(parse_line(f"press {k}"), Command)]
    chord = [k for k in names if isinstance(parse_line(f"press shift+{k}"), Command)]
    mods = [k for k in names if ALIASES.get(k, k) in MODIFIER_FLAGS]
    return alone, [k for k in chord if "`" not in k], mods


def planner_grammar(
    *,
    width: int,
    height: int,
    space: str = "pixels",
    elements=None,
    pointer: bool = False,
    guide: bool = False,
    platform: str | None = None,
    app_client: bool = False,
    draw: bool = True,
    browser: bool = False,
    find: bool = False,
    own_desktop: bool = False,
    blind: bool = False,
    items: bool = False,
) -> str:
    """The reply grammar for one turn. `elements`: the turn's table, or None."""
    grid = space == NORM1000
    w, h = (1001, 1001) if grid else (width, height)
    mac = not browser and not guide and app_client and resolve_platform(platform) == "macos"
    ids = sorted(elements.elements) if elements else []
    enabled = [n for n in ids if elements.get(n).get("enabled") is not False]
    textless = [n for n in ids if takes_no_text(elements.get(n), elements.page is not None)]
    typable = [n for n in enabled if n not in textless]
    rules: dict[str, str] = {
        "x": number_range(0, w - 1),
        "y": number_range(0, h - 1),
        "xy": 'x " " y',
        "w": number_range(1, w),
        "h": number_range(1, h),
        "char": rf'[^"\\{_CONTROL}] | "\\" ["\\nt]',
        "seen": rf'[^"\\{_CONTROL}{_UNSEEN}] | "\\" ["\\]',
        "first": rf'[^ "\\{_CONTROL}{_UNSEEN}] | "\\" ["\\]',
    }
    lines: list[str] = []

    def quoted(name: str, body: str) -> str:
        rules[name] = f'"\\"" {body} "\\""'
        return name

    def words(name: str, limit: int) -> str:
        """Printable text that does not start with a space, at most `limit`."""
        return quoted(name, f"first {_repeat('seen', 0, limit - 1)}")

    def offer(*alts: str) -> None:
        lines.extend(alts)

    offer(f'"say " {quoted("said", "char*")}', f'"note " {quoted("noted", "char*")}')
    if not blind:
        offer('"inspect " xy " " w " " h')
    if not guide:
        rules["done"] = f'"done " {quoted("summary", "char*")}'
        _acting(rules, offer, quoted, words, ids=ids, enabled=enabled, typable=typable, browser=browser, find=find)
        if items:
            offer(
                f'"item " {words("item-name", MAX_ITEM_CHARS)} (" done" | " failed") '
                f'(" " {words("item-result", MAX_RESULT_CHARS)})?'
            )
        if not browser:
            offer(f'"task add " {words("new-task", 500)}', '"task " ("activate " | "done ") [0-9]{1,9}')
            if pointer:
                offer(f'"point " {words("target", MAX_POINT_CHARS)}')
        if mac or browser:
            rules.update(_URL_RULES)
        if mac:
            rules["copy-w"] = number_range(MIN_COPY_PX, w)
            rules["copy-h"] = number_range(MIN_COPY_PX, h)
            offer('"copy " xy " " copy-w " " copy-h')
        opened = []
        if mac or browser:
            opened.append("link")
        if mac:
            opened.append("mail")
        if mac or (own_desktop and not browser):
            # No colon: the parser would read it as a link's scheme.
            rules["app"] = f"app-first {_repeat('app-char', 0, 79)}"
            rules["app-first"] = rf'[^ ":\\{_CONTROL}{_UNSEEN}]'
            rules["app-char"] = rf'[^":\\{_CONTROL}{_UNSEEN}]'
            opened.append("app")
        if opened:
            offer(f'"open \\"" ({" | ".join(opened)}) "\\""')
    else:
        offer('"clear"', f'"point " xy " " {words("label", MAX_LABEL_CHARS)}')
        if ids:
            rules["any-id"] = _any(str(n) for n in ids)
            offer('"point #" any-id " " label')
        if not draw:
            rules["radius"] = number_range(1, max(w, h))
            offer('"circle " xy " " radius', '"arrow " xy " " xy', '"highlight " xy " " w " " h')
    if draw and not browser:
        _drawing(rules, offer, words, guide=guide, ids=ids, w=w, h=h)
    limit = MAX_BROWSER_LINES if browser else MAX_LINES
    loose = '"type " typed'
    start = ""
    if ids and not guide:
        # Where `type` alone goes nowhere it is meant for (elements.typed_nowhere):
        # after a tick, a small model that leaves the number out fills in the
        # field before.
        ticks = [n for n in enabled if elements.get(n).get("role") in TICK_ROLES and has_a_field(elements.elements)]
        nowhere = [f'("press #" | "click #") {_any(str(n) for n in ticks)}'] if ticks else []
        nowhere += [f'"focus #" {_any(str(n) for n in textless)}'] if textless else []
        if nowhere:
            rules["live-id"] = _any(str(n) for n in enabled if n not in ticks)
            rules["loose"] = loose
            rules["nowhere"] = " | ".join(nowhere)
            apart = {loose}
            if textful := [n for n in ids if n not in textless]:
                rules["focus-id"] = _any(str(n) for n in textful)
            else:
                del rules["focus-id"]
                apart.add('"focus #" focus-id')
            rules["firm"] = " | ".join(line for line in lines if line not in apart)
            rules["line"] = 'nowhere | firm ("\\n" loose)?'
            start = '(loose "\\n")? '
    if not start:
        rules["line"] = " | ".join(lines)
    # No newline is required after the last line. A model ends its reply there:
    # made to write the newline first, it goes on to another command.
    root = f'{start}line ("\\n" line){{0,{limit - 1}}} "\\n"?'
    if not guide:  # `done` ends the reply
        root = f'{start}done "\\n"? | {start}line ("\\n" line){{0,{limit - 2}}} ("\\n" done)? "\\n"?'
    return "".join(f"{name} ::= {body}\n" for name, body in {"root": root, **rules}.items())


def _acting(rules, offer, quoted, words, *, ids, enabled, typable, browser: bool, find: bool) -> None:
    alone, chord, mods = _keys()
    rules["key"] = _any(alone)
    rules["chord-key"] = _any(chord)
    rules["modifier"] = _any(mods)
    rules["button"] = _any(("left", "right", "middle"))
    rules["delta"] = '"-"? ([0-9] | [1-9] [0-9]{1,4})'
    rules["ms"] = number_range(0, MAX_WAIT_MS)
    rules["seconds"] = number_range(1, MAX_UNTIL_S)
    typed = quoted("typed", _repeat("char", 1, MAX_TYPE_CHARS))
    offer(
        '"move " xy',
        '"click " xy (" " button)? (" x" [1-3])?',
        '"double " xy',
        '"drag " xy " " xy',
        '"scroll " xy " " delta " " delta',
        f'"type " {typed}',
        '"press " (key | modifier "+" (modifier "+")? (modifier "+")? chord-key)',
        '"hold mouse" (" " button)?',
        '"release mouse"',
        '"wait " ms',
        f'"until " ("gone ")? {words("seen-words", MAX_FIND_CHARS)} (" " seconds)?',
        '"until change" (" " seconds)?',
    )
    if not browser:
        offer('"hold " modifier', '"release " modifier')
    if find:
        offer(f'"find " {words("sought", MAX_FIND_CHARS)}')
    # `click #N` is not in the prompt, but the parser takes it and models write
    # it: left out, the grammar would turn it into a click at made-up numbers.
    if enabled:
        rules["live-id"] = _any(str(n) for n in enabled)
        offer('"press #" live-id', '"click #" live-id')
        if typable:
            rules["type-id"] = _any(str(n) for n in typable)
            offer('"type #" type-id " " typed')
    if ids:
        rules["focus-id"] = _any(str(n) for n in ids)
        offer('"focus #" focus-id')


# http, https and mailto lines that open_links.link_error takes: ASCII, or an
# escape of something printable.
_URL_RULES = {
    "link": '("https://" | "http://") host (":" port)? ([/?#] url-char{0,160})?',
    "host": "[a-zA-Z0-9_] [a-zA-Z0-9._-]{0,252}",
    "port": number_range(1, 65535),
    "url-char": r"[!#$&-;=?-\[\]-~] | escape",
    "escape": '"%" ([2-6] [0-9a-fA-F] | "7" [0-9a-eA-E] | [cC] [3-9] "%" [89abAB] [0-9a-fA-F])',
    "mail": '"mailto:" [a-zA-Z0-9._+-]{1,64} "@" host ("?" mail-field ("&" mail-field)?)?',
    "mail-field": '("subject" | "body") "=" mail-char{0,100}',
    "mail-char": r"[!$'-;=?-\[\]-~] | escape",
}


def _drawing(rules, offer, words, *, guide: bool, ids: list[int], w: int, h: int) -> None:
    rules["radius"] = number_range(1, max(w, h))
    rules["step"] = number_range(1, ink.MAX_STEP)
    rules["id"] = '" @" [A-Za-z0-9_-]{1,24}'
    label = words("label", MAX_LABEL_CHARS)
    rules["rich"] = r'seen | "\\" [nt]'
    rules["card-text"] = f'"\\"" first {_repeat("rich", 0, ink.MAX_CARD - 1)} "\\""'
    rules["answer-text"] = f'"\\"" first {_repeat("rich", 0, ink.MAX_ANSWER - 1)} "\\""'
    if guide:
        rules["color"] = f'" color=" ({_any(ink.COLORS)} | "#" [0-9a-fA-F]{{6}})'
        rules["keep"] = '" keep"'
        rules["width"] = f'" width=" {number_range(1, ink.MAX_WIDTH)}'
        rules["speed"] = f'" speed=" {_any(("slow", "fast"))}'
        rules["opts"] = "id? color? keep?"
    else:
        rules["opts"] = "id?"
    wide = " width?" if guide else ""
    paced = " speed?" if guide else ""
    offer(
        f'"box " xy " " w " " h (" " {label})? opts{wide}',
        f'"circle " xy " " radius (" " {label})? opts{wide}',
        f'"ellipse " xy " " w " " h (" " {label})? opts{wide}',
        f'"arrow " xy " " xy (" " {label})? opts{wide}',
        f'"step " step " " xy (" " {label})? opts',
        f'"label " xy " " {label} opts',
        '"erase @" [A-Za-z0-9_-]{1,24}',
        '"clear"' if not guide else '"highlight " xy " " w " " h (" " label)? opts width?',
        '"answer " answer-text',
    )
    if guide:
        rules["move"] = '"-"? ([0-9] | [1-9] [0-9]{1,2})'
        offer(
            '"card " xy " " card-text opts',
            f'"line " xy " " xy opts{wide}',
            f'"stroke " xy (" " xy){{1,{ink.MAX_STROKE_POINTS - 1}}} opts{wide}{paced}',
            f'"pen " xy (" " move " " move){{1,{ink.MAX_INK_MOVES}}} opts{wide}{paced}',
            f'"marker " xy (" " move " " move){{1,{ink.MAX_INK_MOVES}}} opts{wide}{paced}',
        )
    if ids:
        rules["any-id"] = _any(str(n) for n in ids)
        offer(
            f'"box #" any-id (" " {label})? opts{wide}',
            f'"circle #" any-id opts{wide}',
            f'"arrow #" any-id (" " {label})? opts{wide}',
            f'"step " step " #" any-id (" " {label})? opts',
            f'"label #" any-id " " {label} opts',
            '"answer #" any-id " " answer-text',
        )
