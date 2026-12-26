"""A request the user made in the app's Browser mode, done by the browser extension.

Real sessions of one Hub over real sockets: the app on one side, a stand-in
for the extension on the other. The extension itself: clients/browser/tests.
"""

import asyncio
import json
import time
from contextlib import asynccontextmanager, suppress

import pytest

from fallingfast import server
from fallingfast.config import Config
from brain_host import as_brain_host
from test_server import frame, send
from ws_test_server import APP_OWNER_TOKEN, owner_fields, socket_dir, ws_connection

WAIT = 8


class End:
    """One end of a session: what the brain sent it, in order."""

    def __init__(self, ws):
        self.ws, self.events, self.seq = ws, [], 0
        self.reason = None  # why the browser takes no task
        self.reading = asyncio.create_task(self.read())

    async def read(self):
        with suppress(Exception):
            async for raw in self.ws:
                event = json.loads(raw)
                self.events.append((event["type"], event["data"]))
                await self.heard(event["type"], event["data"])

    async def heard(self, kind, data):
        if kind == "handover.request":
            if self.reason:
                return await send(self.ws, "handover.reply", request_id=data["request_id"], reason=self.reason)
            await self.look()
            await send(self.ws, "handover.reply", request_id=data["request_id"])
        elif kind == "computer.commands":
            await self.look()
            done = [dict(cmd_id=c["cmd_id"], ok=True, at=time.perf_counter()) for c in data["cmds"]]
            await send(self.ws, "computer.command.results", results=done)

    async def look(self):
        # A real browser takes longer than this. The brain trusts only a frame
        # later than the last stop, and Windows' clock ticks every 15.6 ms.
        await asyncio.sleep(0.02)
        self.seq += 1
        await self.ws.send(frame(self.seq, "white" if self.seq % 2 else "black"))
        await send(self.ws, "media.frame.meta", seq=self.seq, width=128, height=96)

    def all(self, kind):
        return [d for k, d in self.events if k == kind]

    async def until(self, kind, n=1, **fields):
        async with asyncio.timeout(WAIT):
            while True:
                found = [d for d in self.all(kind) if fields.items() <= d.items()]
                if len(found) >= n:
                    return found[n - 1]
                await asyncio.sleep(0.01)

    async def ended(self, n=1):
        async with asyncio.timeout(WAIT):
            while True:
                over = [t for t in self.all("task.updated") if t["state"] != "active"]
                if len({t["task_id"] for t in over}) >= n:
                    return over[-1]
                await asyncio.sleep(0.01)


@asynccontextmanager
async def open_hub(tmp_path, monkeypatch, *turns, browsers=1, owner=True):
    script = tmp_path / "script.txt"
    script.write_text("\n---\n".join(turns))
    monkeypatch.setenv("FALLINGFAST_FAKE_SCRIPT_FILE", str(script))
    as_brain_host(monkeypatch, "linux")
    cfg = Config(provider="fake:test", decider="local", stt="off", data_dir=str(tmp_path / "data"))
    hub = server.Hub(cfg, owner_token=APP_OWNER_TOKEN if owner else None)
    with socket_dir() as tmp:
        async with ws_connection(hub.websocket, tmp + "/a") as ws:
            app = End(ws)
            mine = owner_fields(APP_OWNER_TOKEN) if owner else {}
            await send(
                ws,
                "session.create",
                client="tray",
                platform="linux",
                mode="browser",
                modes=["dry-run", "browser"],
                **mine,
            )
            await app.until("session.created")
            yield hub, app, lambda n=0: a_browser(hub, f"{tmp}/b{n}")


@asynccontextmanager
async def a_browser(hub, path):
    async with ws_connection(lambda ws: hub.session(ws, browser=True), path) as ws:
        end = End(ws)
        await send(
            ws,
            "session.create",
            client="browser",
            platform="linux",
            modes=["dry-run", "background"],
            mode="background",
            target_app="Browser",
            capture="app",
            capabilities=["handover"],
        )
        await end.until("session.created")
        yield end


async def ask(app, text="find a train"):
    await send(app.ws, "input.text.append", text=text)


def test_the_browser_does_it_and_the_app_shows_it(tmp_path, monkeypatch):
    async def go():
        async with open_hub(tmp_path, monkeypatch, 'say "Looking"\nnote "9 euro"\ndone "9 euro"') as (
            hub,
            app,
            browser,
        ):
            async with browser() as tabs:
                await ask(app)
                over = await app.ended()
                assert (over["state"], over["title"], over["notes"][-1]) == ("done", "find a train", "9 euro"), over
                assert "Looking" in [d["text"] for d in app.all("say")]
                await app.until("computer.label.updated", label="Listening")
                assert not app.all("computer.commands")
                asked = tabs.all("handover.request")
                assert [(a["text"], a["sender"], a.get("again")) for a in asked] == [("find a train", "user", None)]
                # What it used is on both cards, the same numbers.
                theirs = await tabs.ended()
                assert over["usage"] and over["usage"] == theirs["usage"]
                # The next one goes on in the same place.
                await ask(app, "and the way back")
                await app.ended(2)
                assert tabs.all("handover.request")[-1]["again"] is True

    asyncio.run(go())


@pytest.mark.parametrize(("where", "yes"), [("app", True), ("app", False), ("browser", True)])
def test_a_question_shows_in_both_places_and_the_first_answer_counts(tmp_path, monkeypatch, where, yes):
    async def go():
        async with open_hub(tmp_path, monkeypatch, "press shift+delete", 'done "tried"') as (hub, app, browser):
            async with browser() as tabs:
                await ask(app, "tidy up")
                asked = await app.until("confirm.request")
                assert await tabs.until("confirm.request") == asked
                who = app if where == "app" else tabs
                await send(who.ws, "confirm.reply", confirm_id=asked["confirm_id"], approved=yes)
                for end in (app, tabs):
                    await end.until("confirm.closed", confirm_id=asked["confirm_id"])
                await app.ended()
                ran = [c["line"] for b in tabs.all("computer.commands") for c in b["cmds"]]
                assert ("press shift+delete" in ran) is yes, ran

    asyncio.run(go())


@pytest.mark.parametrize(
    ("text", "line"),
    [
        ("open the form", None),
        ("Open Gmail", None),
        ("open mailto:sam@example.com", None),
        ("open example.com", 'open "https://example.com"'),
    ],
)
def test_only_an_address_opens_without_the_model(tmp_path, monkeypatch, text, line):
    # On the desktop "open X" starts an app; a browser has none to start.
    async def go():
        async with open_hub(tmp_path, monkeypatch, 'done "the model did it"') as (hub, app, browser):
            async with browser() as tabs:
                await ask(app, text)
                if line:
                    assert (await tabs.until("computer.commands"))["cmds"][0]["line"] == line
                else:
                    over = await app.ended()
                    assert (over["state"], over["notes"][-1]) == ("done", "the model did it"), over
                    ran = [c["line"] for b in tabs.all("computer.commands") for c in b["cmds"]]
                    assert ran == ['done "the model did it"']

    asyncio.run(go())


def test_stop_in_either_place_and_a_closed_browser_end_it(tmp_path, monkeypatch):
    async def go():
        async with open_hub(tmp_path, monkeypatch, "press shift+delete") as (hub, app, browser):
            async with browser() as tabs:
                await ask(app, "one")
                await app.until("confirm.request")
                await send(app.ws, "computer.input.nack", scope="escape", cmd_ids=[], released=[])
                assert (await tabs.ended())["state"] == "stopped"
                assert (await app.ended())["state"] == "stopped"

                await ask(app, "two")
                await app.until("confirm.request", 2)
                await send(tabs.ws, "computer.input.nack", scope="escape", cmd_ids=[], released=[])
                over = await app.ended(2)
                assert (over["state"], over["notes"]) == ("stopped", ["Stopped in the browser."])

                await ask(app, "three")
                await app.until("confirm.request", 3)
            over = await app.ended(3)
            assert (over["state"], over["notes"]) == ("stopped", ["Your browser closed, so the task stopped."])
            assert next(iter(hub.sessions)).helper.follower is None

    asyncio.run(go())


def test_go_on_takes_up_a_job_you_stopped_in_the_tray_or_whose_browser_closed(tmp_path, monkeypatch):
    async def go():
        first = 'item "Order 1" done\nitem "Order 2" done\npress shift+delete'
        async with open_hub(tmp_path, monkeypatch, first) as (hub, app, browser):
            async with browser() as tabs:
                await ask(app, "book the orders")
                await app.until("confirm.request")
                await send(app.ws, "computer.input.nack", scope="escape", cmd_ids=[], released=[])
                await app.ended()
                await ask(app, "go on")
                await app.until("confirm.request", 2)
                assert [t["title"] for t in tabs.all("task.updated")][-1] == "book the orders"
            over = await app.ended(2)
            assert over["notes"][-1].endswith('2 items done. Last: Order 2. Say "go on" to do the rest.'), over

    asyncio.run(go())


def test_the_app_going_away_stops_its_browser_task(tmp_path, monkeypatch):
    async def go():
        async with open_hub(tmp_path, monkeypatch, "press shift+delete") as (hub, app, browser):
            async with browser() as tabs:
                await ask(app)
                await app.until("confirm.request")
                await app.ws.close()
                assert (await tabs.ended())["state"] == "stopped"

    asyncio.run(go())


def test_it_waits_for_the_browser_and_says_so(tmp_path, monkeypatch):
    monkeypatch.setattr(server, "BROWSER_SAY_S", 0.1)

    async def go():
        async with open_hub(tmp_path, monkeypatch, 'done "there"') as (hub, app, browser):
            await ask(app)
            assert (await app.until("say"))["text"] == server.OPEN_BROWSER
            async with browser():
                assert (await app.ended())["state"] == "done"
            monkeypatch.setattr(server, "BROWSER_WAIT_S", 0.2)
            await ask(app)
            over = await app.ended(2)
            assert (over["state"], over["notes"]) == ("stopped", [server.NO_BROWSER])
            assert app.all("error")[-1] == {"code": "browser", "message": server.NO_BROWSER}

    asyncio.run(go())


@pytest.mark.parametrize(("why", "says"), [("off", "does not take tasks"), ("busy", "three helpers")])
def test_the_browser_may_say_no(tmp_path, monkeypatch, why, says):
    async def go():
        async with open_hub(tmp_path, monkeypatch, 'done "x"') as (hub, app, browser):
            async with browser() as tabs:
                tabs.reason = why
                await ask(app)
                assert says in (await app.ended())["notes"][0]

    asyncio.run(go())


def test_only_the_app_that_started_the_brain_speaks_for_the_user(tmp_path, monkeypatch):
    async def go():
        async with open_hub(tmp_path, monkeypatch, 'done "x"', owner=False) as (hub, app, browser):
            async with browser() as tabs:
                tabs.reason = "off"
                await ask(app)
                assert "other AIs" in (await app.ended())["notes"][0]
                assert "sender" not in tabs.all("handover.request")[0]

    asyncio.run(go())


def test_another_ai_cannot_use_the_apps_browser_mode(tmp_path, monkeypatch):
    async def go():
        async with open_hub(tmp_path, monkeypatch, 'done "x"') as (hub, app, browser):
            async with browser() as tabs:
                for op, args in (
                    ("run_task", {"text": "buy it"}),
                    ("run_task", {"text": "buy it", "mode": "dry-run"}),
                    ("set_mode", {"mode": "dry-run"}),
                    ("act", {"text": "press enter"}),
                    ("observe", {}),
                ):
                    with pytest.raises(ValueError, match="place='browser'"):
                        await hub.route(op, **args)
                assert not tabs.all("handover.request")

    asyncio.run(go())


def test_words_for_a_task_the_browser_does_without_a_model_are_not_swallowed(tmp_path, monkeypatch):
    async def go():
        async with open_hub(tmp_path, monkeypatch) as (hub, app, browser), browser() as tabs:
            held = asyncio.Event()

            async def hold(kind, data):  # the page is still loading
                if kind == "computer.commands":
                    await held.wait()
                await End.heard(tabs, kind, data)

            tabs.heard = lambda kind, data: asyncio.create_task(hold(kind, data))
            await ask(app, "open example.com")
            await tabs.until("computer.commands")
            await send(app.ws, "input.text.append", text="and then read it", add=True)
            await app.until("error", code="cannot_add")
            held.set()

    asyncio.run(go())
