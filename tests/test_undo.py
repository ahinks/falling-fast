""" "Undo that": a synthetic app drives real session jobs. No capture, input or model service."""

import asyncio

import pytest

from fallingfast import undo
from fallingfast.providers.fake import FakeProvider
from test_routines import app as routine_app

NAME = dict(n=1, role="AXTextField", title="Name", x=4, y=10, w=80, h=16)
BOX = dict(n=2, role="AXCheckBox", title="Weekly summary", value="not checked", x=90, y=10, w=30, h=16)
SEND = dict(n=3, role="AXButton", title="Send", x=90, y=60, w=30, h=16)
TYPED = dict(NAME, value="Jev")
TICKED = dict(BOX, value="checked")


def planner(monkeypatch, *scripts):
    fake = FakeProvider(script=list(scripts))
    monkeypatch.setattr("fallingfast.server.session.get_provider", lambda *_: fake)
    return fake


def shows(client, *tables):
    """The app's next element table after each command it gets."""
    queue = list(tables)

    def after(c):
        c.frame(*queue.pop(0))
        return after if queue else None

    client.after = after


async def run(client, text):
    await client.receive("client.state", held=[], pointer=dict(x=0, y=0), frontmost_app="FixtureApp")
    await client.receive("input.text.append", text=text)
    await asyncio.wait_for(client.session.job, timeout=4)
    return client.data("task.updated")[-1]


def said(client):
    return client.data("say")[-1]["text"]


def session(tmp_path, monkeypatch, test):
    async def go():
        async with routine_app(tmp_path, monkeypatch, mode="background", enabled=False) as client:
            client.frame(NAME, BOX, SEND)
            await test(client)

    asyncio.run(go())


async def filled(client, monkeypatch, script='type #1 "Jev"\npress #2\ndone "filled"\n', *after):
    fake = planner(monkeypatch, script)
    shows(client, *after or [(TYPED, BOX, SEND), (TYPED, TICKED, SEND)])
    await run(client, "fill the form")
    client.commands.clear()
    client.after = None
    return fake


@pytest.mark.parametrize("words", ["undo that", "Take that back, please.", "undo the last request", "deshaz eso"])
def test_these_words_ask_to_undo(words):
    assert undo.asked(words) == "undo"


@pytest.mark.parametrize("words", ["undo", "undo the last three edits", "take that back to the shop", '"undo that"'])
def test_other_words_do_not(words):
    assert undo.asked(words) is None


@pytest.mark.parametrize("field, box", [("AXTextField", "AXCheckBox"), ("field", "checkbox")])  # Windows and Linux
def test_undo_that_clears_the_field_and_the_box_with_no_model(tmp_path, monkeypatch, field, box):
    for control, role in ((NAME, field), (TYPED, field), (BOX, box), (TICKED, box)):
        monkeypatch.setitem(control, "role", role)

    async def test(client):
        fake = await filled(client, monkeypatch)
        calls = len(fake.calls)
        shows(client, (TYPED, BOX, SEND), (TYPED, BOX, SEND), (NAME, BOX, SEND))
        done = await run(client, "undo that")
        assert client.lines[:2] == ["press #2", "focus #1"] and client.lines[2].endswith("+z")
        assert done["state"] == "done" and len(fake.calls) == calls
        assert said(client).startswith("I took back") and "could not" not in said(client)
        assert "Jev" not in said(client)
        client.commands.clear()
        await run(client, "undo that")
        assert client.lines == [] and "already took that back" in said(client)

    session(tmp_path, monkeypatch, test)


def test_a_send_is_named_as_not_undone_and_never_pressed_again(tmp_path, monkeypatch):
    async def test(client):
        await filled(client, monkeypatch, 'press #3\ndone "sent"\n', (NAME, BOX, SEND))
        done = await run(client, "undo that")
        assert client.lines == [] and done["state"] == "stopped"
        assert 'could not undo pressing button "Send"' in said(client) and "try to undo it" in said(client)

    session(tmp_path, monkeypatch, test)


def test_try_to_undo_it_is_an_ordinary_task_that_says_what_was_done(tmp_path, monkeypatch):
    async def test(client):
        await filled(client, monkeypatch, 'press #3\ndone "sent"\n', (NAME, BOX, SEND))
        await run(client, "undo that")
        fake = planner(monkeypatch, 'done "nothing to unsend"\n')
        done = await run(client, "try to undo it")
        prompt = fake.calls[0]["messages"][1].content
        assert "fill the form" in done["title"] and 'pressing button "Send"' in prompt

    session(tmp_path, monkeypatch, test)


def test_text_that_changed_since_is_left_alone(tmp_path, monkeypatch):
    async def test(client):
        await filled(client, monkeypatch, 'type #1 "Jev"\ndone "typed"\n', (TYPED, BOX, SEND))
        client.frame(dict(NAME, value="Jev and more"), BOX, SEND)
        done = await run(client, "undo that")
        assert client.lines == [] and done["state"] == "stopped" and "the text in" in said(client)

    session(tmp_path, monkeypatch, test)


def test_one_press_that_does_not_clear_the_field_is_not_called_done(tmp_path, monkeypatch):
    async def test(client):
        await filled(client, monkeypatch, 'type #1 "Jev"\ndone "typed"\n', (TYPED, BOX, SEND))
        monkeypatch.setattr(undo, "CHECK_S", 0.1)
        shows(client, (TYPED, BOX, SEND), (dict(NAME, value="Je"), BOX, SEND))
        done = await run(client, "undo that")
        assert len(client.lines) == 2 and done["state"] == "stopped"
        assert "did not show as it was before" in said(client)

    session(tmp_path, monkeypatch, test)


def test_a_field_that_held_something_is_not_guessed_at(tmp_path, monkeypatch):
    async def test(client):
        client.frame(dict(NAME, value="old"), BOX, SEND)
        await filled(client, monkeypatch, 'type #1 "Jev"\ndone "typed"\n', (dict(NAME, value="oldJev"), BOX, SEND))
        await run(client, "undo that")
        assert client.lines == [] and "could not undo the text in" in said(client)

    session(tmp_path, monkeypatch, test)


def test_another_app_in_front_is_refused_and_the_record_stays(tmp_path, monkeypatch):
    async def test(client):
        await filled(client, monkeypatch)
        client.session.target_app = "Mail"
        done = await run(client, "undo that")
        assert client.lines == [] and done["state"] == "stopped" and "worked in FixtureApp" in said(client)
        client.session.target_app = "FixtureApp"
        shows(client, (TYPED, BOX, SEND), (TYPED, BOX, SEND), (NAME, BOX, SEND))
        assert (await run(client, "undo that"))["state"] == "done" and len(client.lines) == 3

    session(tmp_path, monkeypatch, test)


def test_the_safety_gate_still_asks_and_no_stops_the_undo(tmp_path, monkeypatch):
    async def test(client):
        danger = dict(BOX, title="Delete after sending")
        client.frame(NAME, danger, SEND)
        await filled(client, monkeypatch, 'press #2\ndone "ticked"\n', (NAME, dict(danger, value="checked"), SEND))
        asked = len(client.data("confirm.request"))
        client.approve = False
        done = await run(client, "undo that")
        assert len(client.data("confirm.request")) == asked + 1 and client.lines == []
        assert done["state"] == "stopped"

    session(tmp_path, monkeypatch, test)


def test_the_next_task_and_time_drop_the_record(tmp_path, monkeypatch):
    async def test(client):
        await filled(client, monkeypatch)
        assert client.session.last_undo.changes[0].value == "Jev"
        await run(client, "scroll down")
        assert client.session.last_undo is None
        client.commands.clear()
        await run(client, "undo that")  # the app's own undo, as before
        assert client.lines[0].startswith("press ") and client.lines[0].endswith("+z")
        monkeypatch.setattr(undo, "KEEP_S", 0.01)
        await filled(client, monkeypatch)
        await asyncio.sleep(0.05)
        assert client.session.last_undo is None

    session(tmp_path, monkeypatch, test)


def test_a_password_field_is_never_remembered(tmp_path, monkeypatch):
    async def test(client):
        secret = dict(NAME, title="Password")
        client.frame(secret, BOX, SEND)
        client.approve = True
        await filled(client, monkeypatch, 'type #1 "hunter2"\ndone "typed"\n', (secret, BOX, SEND))
        assert "hunter2" not in repr(vars(client.session.last_undo))

    session(tmp_path, monkeypatch, test)


@pytest.mark.parametrize("by", ["mcp", "live", "insert"])
def test_an_action_from_elsewhere_drops_the_record(tmp_path, monkeypatch, by):
    async def test(client):
        await filled(client, monkeypatch)
        s = client.session
        assert s.last_undo is not None
        s.target_app = "FixtureApp"
        if by == "mcp":
            await s.call("act", lines=["press f5"])
        elif by == "live":
            await s.live_act(["press f5"])
        else:
            await client.receive("answer.insert", text="a long answer " * 100)
            await asyncio.wait_for(s.job, 4)
        assert client.lines and s.last_undo is None

    session(tmp_path, monkeypatch, test)


def test_text_too_long_to_read_back_is_named_and_left_alone(tmp_path, monkeypatch):
    async def test(client):
        long = "word " * 200
        client.approve = True
        shown = dict(NAME, value=long)
        await filled(client, monkeypatch, f'type #1 "{long}"\ndone "typed"\n', (shown, BOX, SEND))
        done = await run(client, "undo that")
        assert client.lines == [] and done["state"] == "stopped" and "could not undo the text in" in said(client)

    session(tmp_path, monkeypatch, test)
