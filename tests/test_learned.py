"""Learn and replay: what is kept of a finished task, when a request counts as
the same, and a whole browser session against a small pretend shop."""

import asyncio
import json
import os
import time
from dataclasses import replace

import pytest

from fallingfast.brain.loop import RunResult
from fallingfast.commands import parse_line
from fallingfast.config import Config
from fallingfast.elements import parse_table
from fallingfast.providers.fake import FakeProvider
from fallingfast.server.session import HEADER, Session, voice_usage
from fallingfast.tasks.learned import (
    MAX_FAILS,
    OWN_DESKTOP,
    UNUSED_S,
    Learned,
    LearnedError,
    Recorder,
    Step,
    Store,
    address,
)
from test_protocol_spec import client_says, errors, jpeg

SHOP = "https://shop.example"


def el(n, role, title, **more):
    return dict(n=n, role=role, title=title, x=10 * n, y=20, w=8, h=8, **more)


def screen(controls, url=SHOP + "/", text="", seq=1, **more):
    return parse_table(
        dict(
            table=f"t{seq}", frame_seq=seq, frame=[1280, 800], elements=controls, page=dict(url=url, text=text), **more
        )
    )


FIELD, FIND, ADD = el(1, "AXTextField", "Search the shop"), el(2, "AXButton", "Search"), el(3, "AXButton", "Add lamp")


def record(request, *turns, summary="done", tokens=900):
    """`turns`: (table, line, line...); returns what the finished task leaves."""
    r = Recorder(request, "", browser=True)
    table = None
    for table, *lines in turns:
        for line in lines:
            r.acknowledge(parse_line(line, width=1280, height=800, elements=table), None, table)
    return r.result(summary, table, tokens)


def shop(request="search the shop for lamps", typed="lamps", **more):
    start = screen([], "about:blank")
    page = screen([FIELD, FIND, ADD], seq=2)
    found = screen([FIELD, FIND], text="2 results", seq=3)
    return record(request, (start, f'open "{SHOP}/"'), (page, f'type #1 "{typed}"', "press #2"), (found,), **more)


# ------------------------------------------------------------ what is kept
def test_it_keeps_names_and_places_never_what_was_typed_or_read():
    kept = shop()
    assert [s.say(kept.request) for s in kept.steps] == [
        "Open shop.example",
        'Type "lamps" into "Search the shop"',
        'Press "Search"',
    ]
    assert kept.ends == "" and kept.where == "" and [s.changed for s in kept.steps] == [True, False, True]
    text = json.dumps(kept.payload()["steps"])
    assert "lamps" not in text and "results" not in text and "#1" not in text


@pytest.mark.parametrize(
    "url",
    [
        SHOP + "/find?q=lamps&session=8d7f",
        SHOP + "/reset/8d7f6a5b4c3d2e1f0a9b8c7d",
        SHOP + "/#token=abc",
    ],
)
def test_an_address_that_may_hold_something_private_is_not_kept(url):
    assert record("search the shop for lamps", (screen([]), f'open "{url}"')) is None


def test_after_the_question_mark_only_the_users_own_words_stay():
    kept = record("search the shop for red lamps", (screen([]), f'open "{SHOP}/find?q=red+lamps"'))
    assert "lamps" not in json.dumps(kept.payload()["steps"])
    assert kept.fit("search the shop for blue chairs")[0].text == SHOP + "/find?q=blue+chairs"


def test_words_the_model_made_up_end_the_steps_and_the_model_does_the_rest():
    page = screen([FIELD, FIND], seq=2)
    kept = record("send a kind note", (page, "press #2", "press #2", 'type #1 "Dear all"', "press #2"))
    assert len(kept.steps) == 2 and kept.ends == "rest"
    assert record("send a kind note", (page, "press #2", 'type #1 "Dear all"')) is None  # saves next to nothing


@pytest.mark.parametrize("name", ["Password", "Card number", "PIN", "Your API key"])
def test_nothing_goes_into_a_field_that_reads_private(name):
    page = screen([el(1, "AXTextField", name), FIND], seq=2)
    kept = record("fill in abc for me", (page, "press #2", "press #2", 'type #1 "abc"'))
    assert [s.action for s in kept.steps] == ["press", "press"]
    assert record("my password is hunter2, sign in", (page, "press #2", "press #2")) is None


@pytest.mark.parametrize(
    "controls,more",
    [
        ([FIND, el(3, "AXButton", "Search")], {}),
        ([el(2, "AXButton", "Search", twin=True)], {}),
        ([el(2, "AXButton", "Search", dialog="Really?")], {}),
        ([el(2, "AXButton", "")], {}),
        ([FIND], {"truncated": True}),
    ],
)
def test_only_a_control_with_a_name_of_its_own_is_kept(controls, more):
    page = screen(controls, seq=2, **more)
    kept = record("open it all", (screen([]), f'open "{SHOP}/"', f'open "{SHOP}/a"'), (page, "press #2"))
    assert [s.action for s in kept.steps] == ["open", "open"] and kept.ends == "rest"


def test_a_box_is_pressed_again_only_from_the_state_it_was_in():
    def page(value):
        return screen([FIND, el(3, "AXCheckBox", "Weekly summary", value=value)], seq=2)

    kept = record("turn on the weekly summary", (page("not checked"), "press #2", "press #3"))
    step = kept.fit("turn on the weekly summary")[1]
    assert kept.ends == "" and Learned.read(kept.payload()) == kept
    assert step.resolve(page("not checked")).verb == "el_press"
    assert step.resolve(page("checked")) is None  # already on: the model looks instead of turning it off
    # On or off not reported: the steps end before it.
    assert record("turn on the weekly summary", (page(""), "press #2", "press #2", "press #3")).ends == "rest"
    with pytest.raises(ValueError):
        Learned.read({**kept.payload(), "steps": [dict(action="press", role="AXCheckBox", label="Weekly summary")]})


def test_a_key_counts_only_right_after_acting_on_a_control():
    page = screen([FIELD], seq=2)
    kept = record("search the shop for lamps", (page, 'type #1 "lamps"', "press return"))
    assert [s.action for s in kept.steps] == ["type", "key"]
    assert record("search the shop for lamps", (page, "press return")) is None
    kept = record("search the shop for lamps", (page, 'type #1 "lamps"', "press control+a", "press return"))
    assert kept is None


@pytest.mark.parametrize(
    "request_,summary,ends",
    [
        ("export the report", "Exported the report", ""),
        ("make a list for the shop", "Made it", ""),
        ("list the lamps", "ok", "answer"),
        ("what does the lamp cost", "It costs a lot", "answer"),
        ("open the shop and tell me the cheapest lamp", "ok", "answer"),
        ("open the basket", "The basket holds 3 lamps", "answer"),
        ("öffne den Korb", "Darin liegt die grüne Lampe aus Holz", "answer"),
    ],
)
def test_when_the_user_wants_to_know_something_the_model_reads_the_end(request_, summary, ends):
    page = screen([FIND], text="Im Korb: die grüne Lampe aus Holz", seq=2)
    assert record(request_, (page, "press #2"), (page,), summary=summary).ends == ends


# ------------------------------------------------------- the same request?
@pytest.mark.parametrize(
    "said,typed",
    [
        ("Search the shop for lamps.", "lamps"),
        ("  search THE shop   for Lamps ", "Lamps"),
        ("search the shop for chairs", "chairs"),
        ("Search the shop for desk lamps!", "desk lamps"),
        ("search the shop for chairs and put two in the basket", None),
        ("search the shop for chairs, then buy them", None),
        ("search the shop for a very long list of things", None),
        ("search the web for lamps", None),
        ("search the shop for", None),
        ("do not search the shop for lamps", None),
        ("search the shop for lamps tomorrow and pay", None),
    ],
)
def test_other_words_fit_only_where_words_were_typed(said, typed):
    steps = shop().fit(said)
    assert (steps[1].text if steps else None) == typed


def test_a_short_request_or_a_word_said_twice_fits_only_as_it_was():
    page = screen([FIELD, FIND], seq=2)
    short = record("find lamps", (page, 'type #1 "lamps"', "press #2"))
    twice = record("replace lamps with new lamps here", (page, 'type #1 "lamps"', "press #2"))
    assert short.fit("Find lamps") and not short.fit("find chairs")
    assert twice.fit("replace lamps with new lamps here") and not twice.fit("replace chairs with new chairs here")


def test_names_and_addresses_follow_the_new_words_or_nothing_is_replayed():
    page = screen([FIELD, el(2, "AXButton", "Show all lamps")], seq=2)
    kept = record("search the shop for lamps", (page, 'type #1 "lamps"', "press #2"))
    assert kept.fit("search the shop for chairs")[1].label == "Show all chairs"
    first = f'open "{SHOP}/c/lamps"'
    kept = record("search the shop for lamps", (screen([]), first), (page, 'type #1 "lamps"'))
    assert kept.fit("search the shop for lamps") and not kept.fit("search the shop for chairs")


def test_a_name_works_as_a_request():
    kept = replace(shop(), name="Lamp hunt")
    assert kept.fit("run lamp hunt")[1].text == kept.fit("Lamp hunt")[1].text == "lamps"


# ----------------------------------------------------------------- the file
def test_the_file_is_private_and_what_is_damaged_or_old_is_left_out(tmp_path):
    store = Store(tmp_path)
    assert store.load() == (True, [])
    store.keep(shop())
    store.keep(shop("export it all", typed="it"))
    if os.name != "nt":
        assert store.path.stat().st_mode & 0o077 == 0
    data = json.loads(store.path.read_text())
    assert len(data["learned"]) == 2
    data["learned"][0]["steps"][0]["text"] = "file:///etc/passwd"
    data["learned"][1]["kept"] = time.time() - UNUSED_S - 5
    data["learned"] += [{}, None, 3]
    store.path.write_text(json.dumps(data))
    assert store.load() == (True, [])
    store.path.write_text("{")
    with pytest.raises(LearnedError):
        store.keep(shop())
    assert store.path.read_text() == "{"  # never overwritten


def test_two_failures_in_a_row_forget_it_and_a_good_run_starts_over(tmp_path):
    store = Store(tmp_path)
    store.keep(shop())
    one = store.load()[1][0]
    for clean in (False, True, False):
        store.ran(one, clean, 100)
    (row,) = store.load()[1]
    assert (row.fails, row.uses, row.saved) == (MAX_FAILS - 1, 1, 800)
    store.ran(one, False, 0)
    assert store.load()[1] == []


def test_the_list_can_be_named_switched_and_emptied(tmp_path):
    store = Store(tmp_path)
    store.keep(shop())
    store.keep(shop())  # the same request again: replaced, not added
    (one,) = store.load()[1]
    store.change(one.id, name="Lamps")
    store.change(one.id, on=False)
    assert [(r.name, r.on) for r in store.load()[1]] == [("Lamps", False)]
    store.change(on=False)
    assert store.load()[0] is False
    store.change(one.id, remove=True)
    assert store.load() == (False, [])
    with pytest.raises(LearnedError):
        store.change(one.id, remove=True)


@pytest.mark.parametrize("d", [dict(action="run"), dict(action="key", text="cmd+q"), dict(action="open", text="x")])
def test_the_file_cannot_ask_for_anything_else(d):
    with pytest.raises((ValueError, KeyError)):
        Step.read(d, "a b c")


def test_an_address_is_split_at_the_question_mark():
    assert address(SHOP + "/a?b=c") == (SHOP + "/a", "b=c")
    for bad in (
        "https://" + "user:pw" + "@shop.example/",
        "file:///etc/passwd",
        "https://shop.example:x/",
        "shop.example",
    ):
        assert address(bad) is None


# ------------------------------------------------------- a whole session
class Shop:
    """A browser extension's end of the wire, with one site in it."""

    def __init__(self, folder):
        self.events, self.sent, self.lines = [], [], []
        self.url, self.query, self.basket, self.approve = "about:blank", "", 0, True
        self.search, self.add, self.slow, self.dead = "Search", "Add to basket", 0, False
        self.session = Session(
            Config(provider="fake", decider="local", data_dir=str(folder), app_response_timeout_s=0.1), self
        )
        self.session.browser = True

    async def open(self):
        await self.session.create(
            dict(
                mode="background", modes=["background"], target_app="Falling Fast tabs", capture="app",
                capabilities=["ax.elements", "learned"],
            )
        )  # fmt: skip
        self.look()

    def controls(self):
        if not self.url.startswith(SHOP):
            return [], ""
        if self.slow:
            self.slow -= 1
            asyncio.get_running_loop().call_later(0.1, self.look)
            return [], "Loading"
        out = [dict(FIELD, value=self.query), el(2, "AXButton", self.search)]
        if self.query and self.url.endswith("/results"):
            out.append(el(3, "AXButton", self.add))
        return out, f"Results for {self.query}. Basket: {self.basket}"

    def look(self):
        seq = self.session.ring.seq + 1
        self.session.clock.t0_mono -= 0.05
        self.session.media(HEADER.pack(1, 0.1, seq) + jpeg())
        controls, text = self.controls()
        self.session.elements.put(replace(screen(controls, self.url, text, seq), width=128, height=96))

    async def send(self, message):
        event = json.loads(message)
        assert not errors(event), errors(event)
        self.events.append(event)
        d = event["data"]
        if event["type"] == "confirm.request":
            await client_says(
                self.session, "confirm.reply", self.sent, confirm_id=d["confirm_id"], approved=self.approve
            )
        if event["type"] != "computer.commands":
            return
        for c in d["cmds"]:
            cmd = parse_line(c["line"], width=128, height=96, elements=self.session.elements.latest)
            self.lines.append(c["line"])
            if cmd.verb == "open":
                self.url = cmd.args["text"]
            elif cmd.verb == "el_type":
                self.query = cmd.args["text"]
            elif cmd.verb == "el_press" and not self.dead:
                if cmd.args["element"]["title"] == self.search:
                    self.url = SHOP + "/results"
                elif cmd.args["element"]["title"] == self.add:
                    self.basket += 1
            self.look()
            result = dict(cmd_id=c["cmd_id"], ok=True, at=0.5)
            await client_says(self.session, "computer.command.results", self.sent, results=[result])

    async def ask(self, text, **spoken):
        self.lines.clear()
        await client_says(self.session, "input.text.append", self.sent, text=text, **spoken)
        await asyncio.wait_for(self.session.job, timeout=20)
        return [e["data"] for e in self.events if e["type"] == "task.updated"][-1]

    async def learned(self, **data):
        await client_says(self.session, "learned.set", self.sent, **data)
        return [e["data"] for e in self.events if e["type"] == "learned.list"][-1]


TASK = "put lamps in the basket"
TURNS = [f'open "{SHOP}/"', 'type #1 "lamps"\npress #2', "press #3", 'done "Added"']


def in_shop(tmp_path, monkeypatch, play, *scripts):
    """Run `play(shop, planner)`; `scripts` are the planner's turns, in order."""
    monkeypatch.setattr("fallingfast.server.routines.SLOW_S", 0.8)
    planner = FakeProvider(script=[t for s in scripts for t in s])
    monkeypatch.setattr("fallingfast.server.session.get_provider", lambda *_: planner)

    async def run():
        shop = Shop(tmp_path)
        await shop.open()
        try:
            await play(shop, planner)
        finally:
            await shop.session.close()

    asyncio.run(run())


def fresh(shop):
    shop.url, shop.query = "about:blank", ""
    shop.look()


async def teach(shop, text=TASK):
    done = await shop.ask(text)
    assert done["learned"]["state"] == "offer", done
    kept = await shop.learned(task_id=done["task_id"], keep=True)
    fresh(shop)
    return done, kept


def test_offer_keep_replay_with_no_model_call(tmp_path, monkeypatch):
    async def play(shop, planner):
        done, kept = await teach(shop)
        assert done["learned"]["plan"] == [
            "Open shop.example",
            'Type "lamps" into "Search the shop"',
            'Press "Search"',
            'Press "Add to basket"',
        ]
        assert [r["request"] for r in kept["learned"]] == [TASK]
        calls = len(planner.calls)
        for said in (TASK, "Put chairs in the basket."):
            again = await shop.ask(said)
            assert again["state"] == "done" and again["learned"]["state"] == "replayed"
            assert again["usage"]["model_calls"] == 0 and len(planner.calls) == calls
            fresh(shop)
        assert shop.lines[1] == 'type #1 "chairs"' and shop.basket == 3
        assert (await shop.learned())["learned"][0]["uses"] == 2

    in_shop(tmp_path, monkeypatch, play, TURNS)


@pytest.mark.parametrize("known", [False, True])
def test_words_added_once_are_never_kept_and_do_not_count_against_it(known, tmp_path, monkeypatch):
    async def play(shop, planner):
        if known:
            await teach(shop)
        kept = [r.payload() for r in shop.session.learned.load()[1]]
        send, said = shop.send, []

        async def talks(message):
            await send(message)
            if '"press #2"' in message and not said:
                said.append(1)
                await client_says(shop.session, "input.text.append", shop.sent, text="two of them", add=True)

        shop.send = talks
        done = await shop.ask(TASK)
        assert said and done["state"] == "done" and shop.basket == (3 if known else 2), done
        assert done.get("learned", {}).get("state") != "offer", done
        assert [r.payload() for r in shop.session.learned.load()[1]] == kept

    more = [*TURNS[:2], "press #3", "press #3", 'done "Two are in"']
    in_shop(tmp_path, monkeypatch, play, *([TURNS] if known else []), more[2:] if known else more)


def test_new_words_end_the_wait_for_a_control_and_a_failure_with_them_is_not_its_fault(tmp_path, monkeypatch):
    async def play(shop, planner):
        await teach(shop)
        monkeypatch.setattr("fallingfast.server.routines.SLOW_S", 8)
        send, said = shop.send, []

        async def talks(message):
            last = '"press #2"' in message and not said
            if last:
                said.append(time.monotonic())
                shop.query = ""  # nothing found: the button it wants next does not show, and it waits
            await send(message)
            if last:
                said.append(asyncio.create_task(speaks()))

        async def speaks():
            await asyncio.sleep(0.3)
            await client_says(shop.session, "input.text.append", shop.sent, text="or a chair", add=True)

        async def fails(*_a, **_k):
            said.append(time.monotonic())
            return RunResult("error", error="no such thing")

        shop.send = talks
        monkeypatch.setattr("fallingfast.brain.loop.Brain.run", fails)
        shop.events.clear()
        monkeypatch.setattr(f"{__name__}.errors", lambda event: [])
        await shop.ask(TASK)
        assert said[2] - said[0] < 3
        assert shop.session.learned.load()[1][0].fails == 0

    in_shop(tmp_path, monkeypatch, play, TURNS)


class Desk(Shop):
    """A desktop of the assistant's own: nothing is open on it until it opens something."""

    app, roles = "", ("AXTextField", "AXButton")

    async def open(self):
        self.session.browser, self.session.owner = False, True
        await self.session.create(
            dict(mode="background", modes=["background"], capabilities=["ax.elements", "own_desktop", "learned"])
        )
        self.look()

    def look(self):
        seq = self.session.ring.seq + 1
        self.session.clock.t0_mono -= 0.05
        self.session.media(HEADER.pack(1, 0.1, seq) + jpeg())
        if self.app:  # an empty desktop has no list of controls
            box = el(1, self.roles[0], "List name", value=self.query)
            table = screen([box, el(2, self.roles[1], "Create")], "", f"Lists: {self.basket}", seq)
            self.session.elements.put(replace(table, width=128, height=96))

    async def send(self, message):
        event = json.loads(message)
        for c in event["data"].get("cmds", []) if event["type"] == "computer.commands" else []:
            if c["line"].startswith("open "):
                self.app = c["line"][6:-1]
            elif c["line"].startswith("type"):
                self.query = c["line"].split('"')[1]
            elif c["line"] == "press #2":
                self.basket += 1
        await super().send(message)


@pytest.mark.parametrize("roles", [("AXTextField", "AXButton"), ("field", "button")])  # a Mac's, and Windows and Linux
def test_on_its_own_desktop_it_opens_the_app_again_and_repeats_the_rest(tmp_path, monkeypatch, roles):
    monkeypatch.setattr(Desk, "roles", roles)
    monkeypatch.setattr(f"{__name__}.Shop", Desk)
    task = "make a list called milk in the notes app"

    async def play(desk, planner):
        assert desk.session.own_desktop and not desk.session.private_capture
        done = await desk.ask(task)
        assert done["learned"]["plan"] == ["Open Notes", 'Type "milk" into "List name"', 'Press "Create"'], done
        kept = await desk.learned(task_id=done["task_id"], keep=True)
        assert kept["learned"][0]["where"] == OWN_DESKTOP
        calls, desk.app, desk.query = len(planner.calls), "", ""
        desk.session.elements.latest = None
        desk.look()
        again = await desk.ask("make a list called bread in the notes app")
        assert again["learned"]["state"] == "replayed" and len(planner.calls) == calls, again
        assert desk.lines == ['open "Notes"', 'type #1 "bread"', "press #2"] and desk.basket == 2
        # Kept for this desktop only, and nothing the browser learned runs here.
        store = desk.session.learned
        assert store.find(task, "shop.example") is None and store.find(task, "Notes") is None
        store.keep(shop())
        assert store.find("search the shop for lamps", OWN_DESKTOP) is None

    in_shop(tmp_path, monkeypatch, play, ['open "Notes"', 'type #1 "milk"\npress #2', 'done "Made it"'])


@pytest.mark.parametrize("name", ["/usr/bin/kate", "~/notes", "C:\\x.exe", "file:x", "a\nb", "x" * 81])
def test_only_a_name_is_kept_of_an_app(name):
    d = dict(action="open", role="app", text=name)
    with pytest.raises(ValueError):
        Step.read(d, TASK)
    assert Step.read({**d, "text": "Kate"}, TASK).say(TASK) == "Open Kate"


def test_a_spoken_request_repeats_too_and_counts_only_its_speech(tmp_path, monkeypatch):
    async def play(shop, planner):
        await teach(shop)
        calls = len(planner.calls)
        shop.session.transcripts["t1"] = heard = voice_usage()
        heard.record("stt", audio_s=1.5)
        done = await shop.ask("Put chairs in the basket.", transcript_id="t1", modality="voice")
        assert done["learned"]["state"] == "replayed" and len(planner.calls) == calls
        assert done["usage"]["modality"] == "voice" and done["usage"]["model_calls"] == 1
        assert list(done["usage"]["by_kind"]) == ["stt"]

    in_shop(tmp_path, monkeypatch, play, TURNS)


def test_nothing_is_written_before_keep_and_no_is_not_asked_twice(tmp_path, monkeypatch):
    async def play(shop, planner):
        done = await shop.ask(TASK)
        assert not Store(tmp_path).path.exists()
        assert (await shop.learned(task_id=done["task_id"], keep=False))["learned"] == []
        fresh(shop)
        assert "learned" not in await shop.ask(TASK)

    in_shop(tmp_path, monkeypatch, play, TURNS, TURNS)


def test_auto_keeps_without_asking_and_forget_takes_it_back(tmp_path, monkeypatch):
    async def play(shop, planner):
        assert (await shop.learned())["auto"] is False
        assert (await shop.learned(auto=True))["auto"] is True
        done = await shop.ask(TASK)
        assert done["learned"]["state"] == "kept"
        assert len((await shop.learned())["learned"]) == 1
        fresh(shop)
        calls = len(planner.calls)
        assert (await shop.ask(TASK))["learned"]["state"] == "replayed" and len(planner.calls) == calls
        ident = (await shop.learned())["learned"][0]["id"]
        assert (await shop.learned(id=ident, remove=True))["learned"] == []
        fresh(shop)
        done = await shop.ask(TASK)  # learned again, and taken back at once
        assert (await shop.learned(task_id=done["task_id"], keep=False))["learned"] == []
        fresh(shop)
        assert "learned" not in await shop.ask(TASK)
        listed = await shop.learned(on=False)
        assert (listed["on"], listed["auto"]) == (False, True)

    in_shop(tmp_path, monkeypatch, play, TURNS, TURNS, TURNS)


def test_a_renamed_button_hands_over_and_the_new_steps_are_kept(tmp_path, monkeypatch):
    async def play(shop, planner):
        await teach(shop)
        shop.add = "Buy"
        calls = len(planner.calls)
        done = await shop.ask(TASK)
        assert done["learned"] == {"state": "took_over", "steps": 3, "of": 4}
        assert len(planner.calls) == calls + 2 and shop.basket == 2
        assert "already done" in str(planner.calls[calls])
        fresh(shop)
        assert (await shop.ask(TASK))["learned"]["state"] == "replayed"
        assert len(planner.calls) == calls + 2 and shop.basket == 3

    in_shop(tmp_path, monkeypatch, play, TURNS, ["press #3", 'done "Added"'])


def test_a_button_that_does_nothing_this_time_hands_over(tmp_path, monkeypatch):
    async def play(shop, planner):
        await teach(shop)
        shop.dead = True
        done = await shop.ask(TASK)
        assert done["learned"] == {"state": "took_over", "steps": 3, "of": 4}
        assert [line for line in shop.lines if line.startswith("press")] == ["press #2"]

    in_shop(tmp_path, monkeypatch, play, TURNS, ['done "could not"'])


def test_a_slow_page_is_waited_for(tmp_path, monkeypatch):
    async def play(shop, planner):
        await teach(shop)
        shop.slow = 5
        assert (await shop.ask(TASK))["learned"]["state"] == "replayed"

    in_shop(tmp_path, monkeypatch, play, TURNS)


def test_a_question_is_replayed_and_read_by_the_model_once(tmp_path, monkeypatch):
    ask = "how many results for lamps are there"
    turns = [f'open "{SHOP}/"', 'type #1 "lamps"\npress #2', 'done "Two"']

    async def play(shop, planner):
        done, _ = await teach(shop, ask)
        assert done["learned"]["ends"] == "answer"
        calls = len(planner.calls)
        again = await shop.ask(ask)
        assert again["learned"]["state"] == "replayed" and again["notes"][-1] == "Still two"
        assert again["usage"]["model_calls"] == len(planner.calls) - calls == 1

    in_shop(tmp_path, monkeypatch, play, turns, ['done "Still two"'])


def test_every_replay_asks_again_before_a_risky_press_and_no_ends_it(tmp_path, monkeypatch):
    async def play(shop, planner):
        shop.add = "Pay now"
        await teach(shop)
        asked = lambda: sum(e["type"] == "confirm.request" for e in shop.events)  # noqa: E731
        before, calls = asked(), len(planner.calls)
        assert before == 1
        await shop.ask(TASK)
        fresh(shop)
        shop.approve = False
        done = await shop.ask(TASK)
        assert asked() == 3 and done["state"] == "stopped" and shop.basket == 2 and len(planner.calls) == calls

    in_shop(tmp_path, monkeypatch, play, TURNS)


def test_the_switches_stop_replaying_and_offering(tmp_path, monkeypatch):
    async def play(shop, planner):
        _, kept = await teach(shop)
        await shop.learned(id=kept["learned"][0]["id"], on=False)
        assert "learned" not in await shop.ask(TASK)  # the model did it, and it is not offered again
        fresh(shop)
        await shop.learned(id=kept["learned"][0]["id"], remove=True)
        await shop.learned(on=False)
        assert "learned" not in await shop.ask(TASK)

    in_shop(tmp_path, monkeypatch, play, TURNS, TURNS, TURNS)


def test_a_client_that_is_not_the_users_own_app_gets_none_of_it(tmp_path, monkeypatch):
    async def play(shop, planner):
        shop.session.browser = False
        with pytest.raises(ValueError):
            await shop.session.change_learned({})
        assert not shop.session.can_learn("background")

    in_shop(tmp_path, monkeypatch, play)


def test_learned_reads_its_own_payload():
    one = shop()
    assert Learned.read(json.loads(json.dumps(one.payload()))) == one


def test_an_app_still_open_on_its_own_desktop_needs_no_model(tmp_path, monkeypatch):
    """Opening it again changes nothing on screen: that is not a step that did nothing."""
    monkeypatch.setattr(f"{__name__}.Shop", Desk)
    task = "make a list called milk in the notes app"

    async def play(desk, planner):
        other = screen([el(9, "AXButton", "Something else")], "", "", desk.session.ring.seq)
        desk.session.elements.put(replace(other, width=128, height=96))  # another app is in front
        done = await desk.ask(task)
        await desk.learned(task_id=done["task_id"], keep=True)
        calls, desk.query = len(planner.calls), ""  # Notes stays open
        desk.look()
        again = await desk.ask("make a list called bread in the notes app")
        assert again["learned"]["state"] == "replayed" and len(planner.calls) == calls, again
        assert desk.lines == ['open "Notes"', 'type #1 "bread"', "press #2"] and desk.basket == 2

    in_shop(tmp_path, monkeypatch, play, ['open "Notes"', 'type #1 "milk"\npress #2', 'done "Made it"'], ['done "x"'])
