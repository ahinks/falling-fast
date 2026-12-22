"""The scripted oracle for the reflex tests (benchmarks/tasks/reflex.json). The
page changes as it is played, so each turn is written from what the brain sent
and what the page reported, not from a fixed list. Like the everyday oracle it
knows the answers: `key` in the page state is what a test hides."""

from __future__ import annotations

import re

DONE = ['done "played"']


def aim(context: str, state: dict) -> list[str]:
    return ["press {dot}"]


def reaction(context: str, state: dict) -> list[str]:
    # `until` ends its turn and a task gets 6 of them: one per round.
    if "\nNOW GREEN" in context:
        return ["press {Pad}"]
    return ["press {Pad}", 'until "NOW GREEN" 10']


def typing(context: str, state: dict) -> list[str]:
    text = re.search(r"Copy the paragraph into the box, exactly\.\n([^\n]+)", context)[1]
    return ['type {Your copy} "' + text.strip() + '"']


def number(context: str, state: dict) -> list[str]:
    if seen := re.search(r"Number: (\d+)", context):  # the look caught it: a model has it too
        return [f"wait {1300 + 300 * len(seen[1])}", f'type "{seen[1]}"']
    return ["press {Show a number}"]


def sequence(context: str, state: dict) -> list[str]:
    if "\nWatch." in context:
        key = state["key"]
        return [f"wait {600 * len(key) + 400}", *(f"press {{{name}}}" for name in key)]
    return ["press {Show the order}"]


def chimp(context: str, state: dict) -> list[str]:
    # Only the first square still has its name once it is pressed: the rest by place.
    return ["press {1}", *(f"click {x:.0f} {y:.0f}" for x, y in state["key"][1:])]


def verbal():
    met = set()

    def play(context: str, state: dict) -> list[str]:
        word = re.search(r"Word: (\w+)", context)[1]
        seen, _ = word in met, met.add(word)
        return ["press {Seen}" if seen else "press {New}"]

    return play


def oracle(task: dict, state: dict):
    """The turns for one run: the page is opened, then played until it says over."""
    name = task["id"].removeprefix("reflex-")
    play = verbal() if name == "verbal" else globals()[name]
    opened = False

    def turn(context: str) -> list[str]:
        nonlocal opened
        if not opened:
            opened = True
            return [f'open "{{site}}/reflex-{name}.html"']
        return DONE if state.get("over") else play(context, state)

    return turn
