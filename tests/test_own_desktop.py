"""Background on a desktop of the assistant's own (capability `own_desktop`):
the pictures, elements and input are of a desktop the user does not see, so
no target app is needed, `open "Name"` starts apps, and what the client
cannot open is feedback.

No TCP, model or OS input: real WebSocket frames against a fake planner.
"""

import asyncio

from fallingfast.brain.prompt import system_prompt
from fallingfast.server.dispatch import RECOVERY_HINTS
from brain_host import as_brain_host
from test_background_recovery import planner, refuse
from test_server import ack, client, frame, send, until

OWN = dict(platform="linux", capabilities=["ax.elements", "own_desktop"])


def test_the_prompt_says_what_kind_of_desktop_it_is():
    own = system_prompt(platform="linux", app_client=True, own_desktop=True)
    theirs = system_prompt(platform="linux", app_client=True)
    assert 'open "Name"               (start an app' in own and "does not see" in own
    assert "Super key) to open the app search" not in own, "there is no app search"
    assert "Super key) to open the app search" in theirs and "desktop of your own" not in theirs
    assert len(own) - len(theirs) < 600


def test_on_windows_the_prompt_offers_no_shortcuts():
    own = system_prompt(platform="windows", app_client=True, own_desktop=True)
    assert "does not see" in own and 'open "Name"               (start an app' in own
    assert "Press win to open Start" not in own and "ctrl+c and ctrl+v" not in own
    assert 'type "C:\\\\Temp\\\\new.txt"' in own, "paths are written as in the usual prompt"
    assert RECOVERY_HINTS["open_not_here"]


def test_it_opens_apps_reads_the_one_in_front_and_recovers_from_a_refusal(monkeypatch):
    as_brain_host(monkeypatch, "linux")
    seen = []
    turns = [
        ['open "Firefox"', "press enter"],
        ['open "Kate"', 'type "milk"'],
        ['done "opened Kate"'],
    ]
    planner(monkeypatch, turns, seen)

    async def run():
        async with client("background", **OWN) as (ws, s):
            s.cfg.provider = "openrouter:test/planner"
            assert s.own_desktop and s.reads_elements and s.target_app is None
            await send(ws, "input.text.append", text="write a note in an editor")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'open "Firefox"' and c["mode"] == "background"
            await refuse(ws, c, "open_in_use")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'open "Kate"'
            result = dict(cmd_id=c["cmd_id"], at=2, ok=True, observed=dict(via="noop", open="app", opened_app="Kate"))
            await send(ws, "computer.command.results", results=[result])
            await ws.send(frame(18, "blue"))  # its window came up
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"].startswith("type")
            await send(
                ws,
                "ax.elements",
                table="t1",
                frame_seq=18,
                frame=[128, 96],
                elements=[dict(n=1, role="button", title="Save", x=10, y=10, w=80, h=30, enabled=True)],
            )
            await ack(ws, c)
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'done "opened Kate"'
            await ack(ws, c)
            await until(ws, "task.updated", state="done")

    asyncio.run(run())
    prompt, second = seen[1]
    assert "desktop of your own" in prompt
    assert RECOVERY_HINTS["open_in_use"] in second, "and what followed it did not run"
    assert "stays behind" not in seen[2][1], "here an app that opens comes to the front"
    assert '"Save"' in seen[2][1] or "Save" in seen[2][1], "the elements of the app in front"


def test_only_background_and_only_with_the_capability(monkeypatch):
    as_brain_host(monkeypatch, "linux")

    async def run():
        async with client("dry-run", **OWN) as (_, s):
            assert not s.own_desktop and not s.reads_elements
        async with client("background", platform="linux", capabilities=["ax.elements"]) as (_, s):
            assert not s.own_desktop and not s.reads_elements

    asyncio.run(run())


def test_the_linux_prompt_says_how_a_terminal_copies_and_pastes():
    # Ctrl+C in a terminal stops the program there.
    prompt = system_prompt(platform="linux", app_client=True)
    assert "in a terminal they are ctrl+shift+c and ctrl+shift+v" in prompt
    assert "ctrl+shift+v" not in system_prompt(platform="windows", app_client=True)
