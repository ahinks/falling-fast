"""Every MCP tool answers a bad argument with an error, and names what to fix.

A caller of `fallingfast_act` or `fallingfast_point` is another agent, not a person
reading a traceback: it gets one tool result and has to act on it. So a bad
argument comes back as `isError`, with a sentence that says which argument is
wrong, and never as a stack.
"""

from __future__ import annotations

import asyncio
import sys

import pytest
from mcp import Client

from fallingfast.mcp import build
from test_server import client

BAD_CALLS = [
    ("fallingfast_run_task", {"text": ""}),
    ("fallingfast_run_task", {"text": "x", "provider": "bogus:y"}),
    ("fallingfast_act", {"lines": []}),
    ("fallingfast_act", {"lines": ["bogus"]}),
    ("fallingfast_task_status", {"id": 999}),
    ("fallingfast_point", {"instruction": ""}),
    ("fallingfast_decide", {"questions": [{"name": "q"}]}),
    ("fallingfast_set_mode", {"mode": "drive"}),
]


def error_text(result) -> str:
    return " ".join(part.text for part in result.content if getattr(part, "text", None))


@pytest.mark.parametrize(("name", "args"), BAD_CALLS)
def test_a_bad_call_is_a_tool_error_with_a_sentence(name, args):
    async def run():
        async with client() as (ws, s), Client(build(s)) as c:
            result = await c.call_tool(name, args)
            assert result.is_error, f"{name} accepted {args}"
            text = error_text(result)
            assert text.strip(), f"{name} said nothing"
            assert "Traceback" not in text and 'File "' not in text, text
            return text

    text = asyncio.run(run())
    assert text


def test_a_batch_with_a_bad_line_says_which_and_why():
    async def run():
        async with client() as (ws, s), Client(build(s)) as c:
            return error_text(await c.call_tool("fallingfast_act", {"lines": ["drag 1 1 9 9", "rclick 7 5"]}))

    text = asyncio.run(run())
    assert "nothing was run: line 2 ('rclick 7 5')" in text and "drag" not in text


def test_point_says_the_instruction_is_missing():
    """`point ""` used to reach the command parser and come back as
    "invalid command batch", which names neither the tool nor the argument."""

    async def run():
        async with client() as (ws, s), Client(build(s)) as c:
            return error_text(await c.call_tool("fallingfast_point", {"instruction": ""}))

    text = asyncio.run(run())
    assert "instruction" in text and "invalid command batch" not in text


@pytest.mark.skipif(sys.platform == "win32", reason="asyncio has no Unix sockets there")
@pytest.mark.parametrize("op", ["observe", "act", "point", "run_task"])
def test_on_linux_without_the_app_the_answer_says_to_open_it(monkeypatch, op):
    """It used to be "No module named 'Quartz'": only the app has the screen."""
    from fallingfast.mcp import NOT_RUNNING, Bridge

    monkeypatch.setattr("fallingfast.mcp.sys.platform", "linux")
    monkeypatch.setattr("fallingfast.mcp.socket_path", lambda _: "/nonexistent/socket")
    with pytest.raises(ValueError, match="open it from the app menu") as said:
        asyncio.run(Bridge().call(op))
    assert str(said.value) == NOT_RUNNING


def test_the_linux_doctor_names_nothing_of_a_mac(monkeypatch, capsys, tmp_path):
    from fallingfast import cli

    monkeypatch.setattr(cli.sys, "platform", "linux")
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("XDG_SESSION_TYPE", "wayland")
    monkeypatch.setenv("XDG_CURRENT_DESKTOP", "KDE")
    for name in ("OPENAI_API_KEY", "OPENROUTER_API_KEY", "ANTHROPIC_API_KEY"):
        monkeypatch.delenv(name, raising=False)
    assert cli.main(["doctor"]) == 0
    out = " ".join(capsys.readouterr().out.split())
    assert "Desktop session: Wayland (KDE)" in out
    for word in ("Quartz", "FallingFast.app", "Mac", "Keychain", "System Settings"):
        assert word not in out, word
