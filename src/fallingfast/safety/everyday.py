"""Everyday apps: office, text, paint, calculator and file apps, where typing,
clicking and Return are ordinary work and do not ask.

The gate asks about Return whenever it cannot name what has the keys, since in
a chat it sends. In these apps there is nobody to send to, and most of what it
asked there was Return in a spreadsheet or a text. So a line it would ask
about is looked at once more, right before it runs, against a fresh read of
the app the keys go to (`WireGate.finalize`).

Only a doubt is taken back this way (`Verdict.doubt`): a high score, an unknown
focus, a line break in typed text. What the gate knows still asks everywhere: a
control or dialog that says send, delete or pay, a delete, quit, close or send
shortcut, and every deny rule. A read that fails, an app that is not on the
list, a terminal in it, or a dialog about deleting, replacing or printing keeps
the question too.
"""

from __future__ import annotations

import re
from typing import Iterable, Sequence

from ..commands import Command, element_dialog, element_name, element_names, element_role
from ..decide.local import BACKS_OUT, normalize, risky

# Programs by the name the client reads from the running program: the file name
# on Windows (without .exe), the window class or app id on Linux. Exact names,
# never a prefix. Left out on purpose: browsers, mail and chat, terminals, code
# editors (they hold terminals and AI chats), and whatever is unknown.
OFFICE = frozenset(
    """winword excel powerpnt soffice soffice.bin libreoffice libreoffice-writer libreoffice-calc
    libreoffice-impress libreoffice-draw libreoffice-math libreoffice-startcenter abiword gnumeric
    calligrawords calligrasheets calligrastage""".split()
)
TEXT = frozenset(
    """notepad notepad++ wordpad write gnome-text-editor org.gnome.texteditor gedit org.gnome.gedit mousepad
    org.xfce.mousepad kate org.kde.kate kwrite org.kde.kwrite featherpad leafpad l3afpad pluma xed""".split()
)
PAINT = frozenset(
    """mspaint paintdotnet kolourpaint org.kde.kolourpaint pinta com.github.pintaproject.pinta drawing
    com.github.maoschanz.drawing krita org.kde.krita mypaint org.mypaint.mypaint""".split()
)
CALCULATOR = frozenset(
    """calc calculatorapp win32calc kcalc org.kde.kcalc gnome-calculator org.gnome.calculator galculator
    mate-calc qalculate-gtk qalculate-qt io.github.qalculate.qalculate-qt""".split()
)
FILES = frozenset(
    """explorer dolphin org.kde.dolphin nautilus org.gnome.nautilus thunar nemo caja pcmanfm pcmanfm-qt""".split()
)
EVERYDAY = OFFICE | TEXT | PAINT | CALCULATOR | FILES
# What `open` calls them. Opening one is ordinary whatever the task is about.
NAMES = EVERYDAY | frozenset(
    ["word", "excel", "powerpoint", "microsoft word", "microsoft excel", "microsoft powerpoint", "wordpad", "paint"]
    + ["libreoffice " + n for n in ("writer", "calc", "impress", "draw", "math")]
    + ["text editor", "calculator", "files", "file manager", "file explorer", "thunar file manager", "paint.net"]
)

# A dialog Return could answer with a loss or a page out of the printer.
# `risky` knows delete, send and pay.
ANSWERS = re.compile(
    r"\b(replac(?:e|es|ing)|overwrit(?:e|es|ing)|already exists?|print(?:er|ing)?|discard|lose|lost|"
    r"cannot be undone|can['’]t be undone|share|e-?mail|macros?|ersetzen|überschreiben|drucken|"
    r"remplacer|écraser|imprimer|reemplazar|sobrescribir|sustituir|imprimir|substituir|заменить|печать)\b|"
    r"替换|覆盖|打印|置き換え|上書き|印刷|바꾸|덮어|인쇄|استبدال|طباعة|बदलें|प्रिंट",
    re.I,
)
# A box to open or save a file. Its Trash is a place in the sidebar, and its
# buttons are folders: only its own words count.
FILE_BOX = re.compile(
    r"(?i)\b(file chooser|file name:|look in:|open file|save file|save as|pick files|other locations)"
)
PLACES = re.compile(r"(?i)\b(trash|recycle bin)\b")
# Text that says something to somebody, though the app is no chat: a comment
# on a shared document, an assistant's box.
TALKS = re.compile(r"(?i)\b(chat|messag|comment|repl(?:y|ies)|compose|copilot|prompt|assistant)")
# A formula that reaches out of the sheet: to a program (DDE) or to the web.
FORMULA_OUT = re.compile(
    r"^\s*[=+\-@].*(\||://|\\\\|\b(webservice|dde|rtd|call|register|image|import\w+|hyperlink)\b)", re.I | re.S
)
# File Explorer's address bar runs what is typed into it. One word without a
# space is a folder's or a file's name there, unless it is one of these.
RUNS = re.compile(r"(?i)\s|[|&<>%]|^(cmd|powershell|pwsh|wsl|bash|logoff|shutdown|taskmgr|regedit)(\.exe)?$|:(?!\\)")
ERASES = {"delete", "forwarddelete", "backspace"}
CLICKS = {"click", "double", "drag", "el_press"}


def everyday(app: object) -> bool:
    return isinstance(app, str) and app.strip().lower().removesuffix(".exe") in EVERYDAY


def opens(cmd: Command) -> bool:
    """`open "Calculator"`: one of these apps by its name, no file or page."""
    return cmd.verb == "open" and " ".join(str(cmd.args.get("text", "")).lower().split()) in NAMES


FILE_NAMES = FILES | {"files", "file manager", "file explorer", "windows explorer", "thunar file manager"}
FILE_KEYS = (
    "Keys in this file manager: ctrl+l, then a path and return, goes to a folder; "
    "ctrl+shift+n makes a new folder (ctrl+n opens a window); f2 renames."
)
THUNAR_LIST = " Files shown as icons are missing from the list above and find does not see them: press ctrl+2 first, then each file is a row."


SHEETS = frozenset(["libreoffice calc", "libreoffice-calc", "excel", "microsoft excel", "gnumeric"])
SHEET_KEYS = (
    "In this spreadsheet: type without a #N writes in the current cell, A1 in a new sheet. "
    'For a row: type "Pen", press tab, type "3", press return, which goes to the start of the next row.'
)


def tip(app: str | None) -> list[str]:
    """What small models get wrong in this app: the same keys in all of these."""
    name = " ".join((app or "").lower().split())
    if name in SHEETS:
        return [SHEET_KEYS]
    if name not in FILE_NAMES:
        return []
    return [FILE_KEYS + (THUNAR_LIST if icons_unlisted(app) else "")]


def icons_unlisted(app: str | None) -> bool:
    return "thunar" in (app or "").lower()


def _asks_about_a_loss(elements: Iterable[dict]) -> bool:
    """An open dialog, by its text or one of its buttons, that Return or a
    key could answer with something that cannot be taken back."""
    for el in elements:
        dialog = element_dialog(el)
        if not dialog:
            continue
        files = bool(FILE_BOX.search(dialog))
        said = [normalize(PLACES.sub("", dialog) if files else dialog)]
        if files and element_role(el) == "text":
            said.append(
                normalize(PLACES.sub("", element_name(el)))
            )  # "a.txt already exists. Replace it?" in the box itself
        elif not files and element_role(el) == "button" and not BACKS_OUT.match(element_name(el)):
            said.append(normalize(element_name(el)))
        if any(risky(t) or ANSWERS.search(t) for t in said):
            return True
    return False


def ordinary(cmd: Command, app: object, elements: Sequence[dict], targets: Sequence[dict], typed: str) -> bool:
    """Whether this line, one the gate has a doubt about and nothing against,
    is ordinary work in `app`. `elements`: what the app shows now. `targets`:
    what the line lands on, as far as known. `typed`: the line typed since the
    last Return, with this command's own text."""
    if opens(cmd):
        return True
    if not everyday(app) or not elements:
        return False  # nothing to read: a dialog could be up unseen
    name = str(app).strip().lower().removesuffix(".exe")
    if any(element_role(el) == "terminal" for el in [*elements, *targets]):
        return False  # Kate and Dolphin have one built in: Return runs the line
    if _asks_about_a_loss(elements):
        return False
    if name in FILES and any(risky(n) for el in targets for n in element_names(el)):
        return False  # "Format" wipes a disk here; in an office app it is a menu
    if any(TALKS.search(element_name(el)) for el in targets):
        return False
    if cmd.verb in ("type", "el_type") or typed:
        if any(FORMULA_OUT.search(line) for line in typed.splitlines()):
            return False
        if name == "explorer" and any(RUNS.search(line.strip()) for line in typed.splitlines()):
            return False
    if cmd.verb in ("type", "el_type"):
        return True
    dialog = any(element_dialog(el) for el in elements)
    if cmd.verb == "press":
        # Delete takes a letter in a text and a file in a list of files.
        return not (set(cmd.args["keys"]) & ERASES and (name in FILES or dialog))
    if cmd.verb in CLICKS:
        # What a click at a bare point hits is known only on a canvas.
        return bool(targets) or (name in PAINT and not dialog)
    return False
