"""A long list shared out over three tabs: real sessions, one order desk, a model that reads its prompt."""

import asyncio
import re
from types import SimpleNamespace

import pytest
import test_repeat
from test_repeat import CODES, HOST, Orders, Site
from test_protocol_spec import client_says

from fallingfast.brain.split import Plan, Share, depends, number
from fallingfast.commands import parse_line
from fallingfast.providers.fake import FakeProvider

TASK = "close all orders"
NAMES = [
    f"{name} {last}" for last in ("Berg", "Costa", "Dahl") for name in test_repeat.NAMES[:12]
]  # nobody orders twice


class Office:
    """The orders, as every tab sees them, and every tab there is."""

    def __init__(self, folder, total=30, most=3):
        self.folder, self.total, self.most = folder, total, most
        self.booked, self.closed, self.tabs = [], [], []
        self.links = []
        self.lists = []  # (tab, order it had done) for each time a model was asked about the list
        self.notice, self.says = "", "closed"
        self.idle = 0  # requests to a model that had nothing left to do

    async def tab(self):
        tab = Tab(self)
        self.tabs.append(tab)
        await tab.open()
        return tab

    async def part(self, session, text):
        if len(self.tabs) >= self.most:
            return None
        return (await self.tab()).session

    @property
    def lead(self):
        return self.tabs[0]


class Tab(Orders):
    pays = None  # an order whose Close button pays
    rogue = False
    muddled = False  # now and then it means another tab's order
    silent = False  # never writes that an order is finished
    fickle = False  # goes on to the next one in another way each time
    hasty = False  # writes that an order is finished before it saw what its press did
    lazy = ()  # orders it takes for finished once they are booked

    def __init__(self, office):
        super().__init__(office.folder)
        self.office, self.site.total, self.reported = office, office.total, set()
        self.did = set()  # the orders closed in this tab
        self.asked_model, self.slow_s = 0, 0
        self.session.part = office.part
        make = self.session.brain

        def brain(*a, **k):
            b = make(*a, **k)
            b.provider = FakeProvider(script=[])
            stream = b.provider.stream

            def reads(messages, **kw):
                self.asked_model += 1
                b.provider.scripts = [self.think(str(messages[-1].content))]
                return stream(messages, **kw)

            b.provider.stream = reads
            return b

        self.session.brain = brain

    def table(self):
        o, k = self.office, self.at
        if self.url == "about:blank":
            return Site().list(links=["Order 1"], top="nothing")
        if self.stage == "list":
            done = [n for n, _ in o.closed]
            left = f"{o.total - len(done)} of {o.total} orders are open."
            says = o.says if callable(o.says) else lambda n: o.says
            return self.site.list(top=f"{left}{o.notice}", row=lambda n: says(n) if n in done else "open")
        return self.site.booked(k) if k in o.booked else self.site.form(k)

    def controls(self):
        if self.url == "about:blank":
            return [], ""
        return super().controls()

    async def send(self, message):
        await asyncio.sleep(self.slow_s)
        await super().send(message)

    def look(self):
        if self.lines and (m := re.fullmatch(r'open "(.*?)(?:/order/(\d+)|/)"', self.lines[-1])):
            self.at, self.stage = int(m[2] or 0), "form" if m[2] else "list"
            self.url = m[1] + "/"
        super().look()

    def press(self, n):
        o = self.office
        if self.stage == "list":
            self.at, self.stage = n, "form"
        elif n == 3 and self.at not in o.booked:
            o.booked.append(self.at)
        elif n == 3:
            o.closed.append((self.at, self.query))
            self.did.add(self.at)
            self.stage = "list"

    def think(self, prompt):
        """What a model that reads this prompt would write."""
        k = self.at
        if self.url == "about:blank":
            return f'open "{HOST}/"'
        if self.stage != "list":
            if self.hasty and k not in self.office.booked:
                after = f'\nopen "{HOST}/order/{k + 1}"' if k < self.office.total else ""
                return f'type #2 "{NAMES[k]}"\npress #3\nitem "Order {k}" done "booked"{after}'
            if k in self.lazy and k in self.office.booked and "Yours: " in prompt:
                return f'item "Order {k}" done "booked"'
            return f'type #2 "{CODES[k] if k in self.office.booked else NAMES[k]}"\npress #3'
        done = {n for n, _ in self.office.closed}
        if self.lazy and "Yours: " not in prompt and "still shows" not in prompt:
            done |= set(self.lazy) & set(self.office.booked)  # "never do these again"
        self.office.lists.append((self.office.tabs.index(self), k))
        said = ""
        if self.muddled and self.asked_model % 3 == 0:
            other = next((t.at for t in self.office.tabs if t is not self and t.stage != "list"), 0)
            if other:
                return [f'item "Order {other}" done "x"', f"press #{other}"][self.asked_model // 3 % 2]
        if k in done and k not in self.reported:
            self.reported.add(k)
            said = "" if self.silent else f'item "Order {k}" done "code {CODES[k]}"\n'
        shared, after = "Yours: " in prompt and not self.rogue, 0
        if shared and (m := re.search(r"(?:Now|Then) open Order (\d+)", prompt)):
            after = int(m[1])
        elif shared:
            self.office.idle += self.stage == "list"
            return said or 'say "nothing left"'
        after = after or next((n for n in range(1, self.office.total + 1) if n not in done), 0)
        if after and self.fickle and self.asked_model % 2:
            return f'{said}open "{HOST}/order/{after}"'
        return said + (f"press #{after}" if after else 'done "All closed"')


def play(tmp_path, monkeypatch, check, total=30, task=TASK, **more):
    monkeypatch.setattr(test_repeat, "NAMES", NAMES)

    async def go():
        office = Office(tmp_path, total)
        await office.tab()
        for name, value in (dict(share_lists="on") | more).items():
            setattr(office.lead.session.cfg, name, value)
        try:
            await check(office, asyncio.create_task(office.lead.ask(task)))
        finally:
            for tab in office.tabs:
                await tab.session.close()

    asyncio.run(asyncio.wait_for(go(), 60))


def each_once(office):
    assert sorted(office.booked) == list(range(1, office.total + 1)), "every order booked, none twice"
    assert sorted(office.closed) == [(k, CODES[k]) for k in range(1, office.total + 1)]


async def until(what, seconds=20):
    async with asyncio.timeout(seconds):
        while not what():
            await asyncio.sleep(0.005)


def notes(office):
    s = office.lead.session
    return s.tasks.notes(next(iter(s.user_tasks)))[-1]


def test_three_tabs_do_every_item_once(tmp_path, monkeypatch):
    async def check(office, asked):
        done = await asked
        assert done["state"] == "done", notes(office)
        each_once(office)
        assert len(office.tabs) == 3 and all(len(t.did) for t in office.tabs[1:])
        assert "30 items done" in notes(office) and "steps needed no model" in notes(office)
        questions = [e for t in office.tabs for e in t.events if e["type"] == "confirm.request"]
        assert len(questions) == 1, "one yes for Book holds in every tab"
        assert done["usage"]["model_calls"] == sum(t.asked_model for t in office.tabs), "every tab is counted"
        assert not any(t.session.part_of or t.session.unfinished for t in office.tabs)
        assert office.lead.session.tabs is None

    play(tmp_path, monkeypatch, check)


def test_a_tab_that_closes_gives_its_items_back(tmp_path, monkeypatch):
    async def check(office, asked):
        await until(lambda: len(office.tabs) == 3 and office.tabs[1].stage == "form" and office.tabs[1].did)
        await office.tabs[1].session.close()
        open_there = office.tabs[1].at
        assert (await asked)["state"] == "done", notes(office)
        each_once(office)
        assert open_there in {k for k, _ in office.closed}

    play(tmp_path, monkeypatch, check)


@pytest.mark.parametrize("which", [0, 2])
def test_one_stop_ends_all(tmp_path, monkeypatch, which):
    async def check(office, asked):
        await until(lambda: len(office.tabs) == 3 and all(len(t.did) > 1 for t in office.tabs))
        tab = office.tabs[which]
        await client_says(tab.session, "computer.input.nack", tab.sent, scope="escape", cmd_ids=[], released=[])
        lines = [len(t.lines) for t in office.tabs]
        await asyncio.sleep(0.2)
        assert lines == [len(t.lines) for t in office.tabs]
        assert not any(t.session.job and not t.session.job.done() for t in office.tabs)
        asked.cancel()
        # "go on" knows what every tab finished.
        kept = office.lead.session.unfinished.items
        assert {int(name.split()[1]) for name in kept.done} >= set.union(*(t.did - {t.at} for t in office.tabs[1:]))

    play(tmp_path, monkeypatch, check)


def test_a_tab_cannot_touch_what_is_not_its_own(tmp_path, monkeypatch):
    """Tabs that always open the first open order there is, whoever has it."""
    monkeypatch.setattr(Tab, "rogue", True)

    async def check(office, asked):
        await until(lambda: asked.done(), 40)
        assert len(office.booked) == len(set(office.booked)) and len(office.closed) == len(set(office.closed))

    play(tmp_path, monkeypatch, check)


def test_a_model_that_mixes_up_the_tabs_does_no_harm(tmp_path, monkeypatch):
    """Its line for another tab's order is not counted, not run, and does not end the job."""
    monkeypatch.setattr(Tab, "muddled", True)

    async def check(office, asked):
        done = await asked
        assert done["state"] == "done", notes(office)
        each_once(office)
        assert "30 items done" in notes(office)

    play(tmp_path, monkeypatch, check)


def test_a_model_that_never_says_what_is_finished(tmp_path, monkeypatch):
    monkeypatch.setattr(Tab, "silent", True)

    async def check(office, asked):
        done = await asked
        assert done["state"] == "done", notes(office)
        each_once(office)
        assert len(office.tabs) == 3 and "30 items done" in notes(office)
        assert "steps needed no model" in notes(office) and "Order 7: closed" in notes(office)
        assert not office.idle, "a tab with nothing left asks no model"

    play(tmp_path, monkeypatch, check)


def test_done_written_before_the_result_was_seen_does_not_count(tmp_path, monkeypatch):
    """Book is not the last step, and a helper that wrote both in one reply left 14 orders open."""

    async def check(office, asked):
        await until(lambda: len(office.tabs) == 3)
        for tab in office.tabs:
            tab.hasty = True
        done = await asked
        assert done["state"] == "done", notes(office)
        each_once(office)
        assert "30 items done" in notes(office)

    play(tmp_path, monkeypatch, check)


def test_what_the_list_still_shows_open_is_done_after_all(tmp_path, monkeypatch):
    monkeypatch.setattr(Tab, "lazy", (12, 17, 23))

    async def check(office, asked):
        done = await asked
        assert done["state"] == "done", notes(office)
        each_once(office)
        assert "30 items done" in notes(office)

    play(tmp_path, monkeypatch, check)


def test_a_list_that_never_changes_gives_nothing_back():
    rows = {f"Order {k}": (f"Order {k}", "open") for k in range(1, 15)}
    share = Share(Plan(f"{HOST}/", "Order 1", list(rows)[1:], None, rows=rows))

    def seen(closed):
        now = [(k, (k, "closed") if number(k) in closed else row) for k, row in rows.items()]
        return SimpleNamespace(url=f"{HOST}/", rows_like=lambda label: now)

    done = ["Order 2", "Order 3", "Order 4", "Order 5"]
    assert share.untouched(seen({"2", "3", "4"}), done) == ["Order 5"]
    assert share.untouched(seen({"2", "3", "4", "5"}), done) == []
    assert share.untouched(seen(set()), done) == [], "this list does not tell"


def fickle(office):
    office.lead.fickle = True
    make = office.tab

    async def tab():
        t = await make()
        t.fickle = True
        return t

    office.tab = tab


def test_the_app_opens_a_tabs_next_item_whatever_way_the_model_does_it(tmp_path, monkeypatch):
    async def check(office, asked):
        fickle(office)
        assert (await asked)["state"] == "done", notes(office)
        each_once(office)
        assert len(office.lists) <= 12, "the first ones, one or two a tab, every tenth, and the end"
        assert re.search(r"Order \d+: closed \(.+, .+\)", notes(office)), "with what was typed"

    play(tmp_path, monkeypatch, check)


@pytest.mark.parametrize("why", ["a notice", "other words"])
def test_the_model_looks_when_the_list_says_something_new(tmp_path, monkeypatch, why):
    async def check(office, asked):
        fickle(office)
        await until(lambda: len(office.closed) >= 12)
        before = len(office.lists)
        if why == "a notice":
            office.notice = " Orders are paused. Please wait."
        else:
            office.says = lambda n: "closed" if n < 6 else "sent back"
        await until(lambda: len(office.lists) > before)
        assert (await asked)["state"] == "done", notes(office)
        each_once(office)

    play(tmp_path, monkeypatch, check)


def test_new_words_bring_it_back_to_one_tab(tmp_path, monkeypatch):
    async def check(office, asked):
        await until(lambda: len(office.tabs) == 3 and all(t.did for t in office.tabs))
        others = office.tabs[1:]
        # Typed at another tab, it is still about the whole job.
        await client_says(others[0].session, "input.text.append", others[0].sent, text="and be quick", add=True)
        await until(lambda: not any(t.session.job and not t.session.job.done() for t in others))
        assert (await asked)["state"] == "done", notes(office)
        each_once(office)

    play(tmp_path, monkeypatch, check)


def test_a_question_of_another_tab_is_answered_at_the_first(tmp_path, monkeypatch):

    def table(self, was=Tab.table):
        t = was(self)
        if self.stage != "list" and self.at in (20, 21) and self.at in self.office.booked:
            t.elements[3]["help"] = "Pay now and close"
        return t

    monkeypatch.setattr(Tab, "table", table)

    async def check(office, asked):
        assert (await asked)["state"] == "done", notes(office)
        each_once(office)
        seen = [e["data"]["summary"] for e in office.lead.events if e["type"] == "confirm.request"]
        assert sum("Close order" in q for q in seen) == 2, seen

    play(tmp_path, monkeypatch, check)


@pytest.mark.parametrize(
    "why",
    [
        dict(total=14),
        dict(task="close orders until the budget is used"),
        dict(share_lists="auto"),  # the test model is on this computer
        dict(share_lists="off"),
        dict(repeat_steps=False),
    ],
)
def test_it_stays_in_one_tab(tmp_path, monkeypatch, why):
    async def check(office, asked):
        assert (await asked)["state"] == "done"
        each_once(office)
        assert len(office.tabs) == 1

    play(tmp_path, monkeypatch, check, **why)


def test_without_another_helper_the_first_does_it_all(tmp_path, monkeypatch):
    async def check(office, asked):
        office.most = 1
        assert (await asked)["state"] == "done", notes(office)
        each_once(office)

    play(tmp_path, monkeypatch, check)


# -------------------------------------------------------------------- the list


def share(n=20):
    names = [f"Order {k}" for k in range(4, 4 + n)]
    return Share(Plan(HOST + "/", names[0], names[1:], (HOST + "/order/", "")))


def command(line):
    return parse_line(line)


def test_blocks_are_handed_out_once_and_come_back():
    s = share()
    lead, b, c = s.lead, s.seat(), s.seat()
    assert lead.items == [f"Order {k}" for k in range(4, 10)] and (b.items[0], c.items[0]) == ("Order 10", "Order 15")
    given = [x for seat in (lead, b, c) for x in seat.items]
    assert len(given) == len(set(given))
    assert "not yours" in b.miscounts(command('item "Order 4" done "x"')) and not b.miscounts(
        command('item "Order 10" done "x"')
    )
    b.ran(command('item "Order 4" done "x"'))
    assert "Order 4" in lead.items and "Order 10" in b.items
    s.open[2] = "Order 10"
    s.leave(2)
    assert s.half == ["Order 10"] and "Order 10" in lead.items and s.free[0] == "Order 11" and b.over


def test_the_next_item_is_named_with_its_address_when_its_row_is_out_of_view():
    seat = share(3).lead
    at, link = SimpleNamespace, SimpleNamespace(role="link", name="Order 5")
    named = f'Then open Order 5. Its row is out of view, so write: open "{HOST}/order/5"'
    assert named in seat.hint(at(url=HOST + "/", controls=[])), "a small model made up a number for it"
    assert "out of view" not in seat.hint(at(url=HOST + "/", controls=[link]))
    assert "out of view" not in seat.hint(at(url=HOST + "/order/4", controls=[])), "the list comes first"
    seat.ran(command('item "Order 4" done'))
    assert f'Now open Order 5. Its row is out of view, so write: open "{HOST}/order/5"' in seat.hint(
        at(url=HOST + "/", controls=[])
    )
    seat.share.urls = None  # addresses that do not tell which item
    assert "out of view" not in seat.hint(at(url=HOST + "/", controls=[]))


def test_an_item_is_finished_or_given_up_before_the_next():
    seat = share(3).lead  # its first is open
    assert "First Order 4, which you opened" in seat.hint() and "Then open Order 5" in seat.hint()
    five = command(f'open "{HOST}/order/5"')
    assert "Order 4 is not finished, so Order 5 was not opened" in seat.refuses(five, HOST + "/order/4")
    assert not seat.refuses(command(f'open "{HOST}/order/4"'), HOST + "/"), "it may open it again"
    assert not seat.refuses(command(f'open "{HOST}/"'), HOST + "/order/4"), "and look at the list"
    seat.ran(command('item "Order 4" failed "no such colour"'))
    assert not seat.refuses(five, HOST + "/") and "Now open Order 5" in seat.hint()
    for k in (5, 6):
        seat.ran(command(f'open "{HOST}/order/{k}"'))
        assert ("nothing is left" in seat.hint()) == (k == 6)
        seat.ran(command(f'item "Order {k}" done'))
    assert seat.over


def test_an_address_names_its_item():
    s = share()
    assert s.label(HOST + "/order/7#top") == "Order 7" == s.label("Order 7")
    assert not s.label(HOST + "/order/99") and not s.label("All orders") and not s.label(HOST + "/")


@pytest.mark.parametrize(
    ("task", "one_tab"),
    [
        ("Close every open order. When all are closed, tell me the day code on the first page.", False),
        ("Approve the invoices and tell me how many", False),
        ("Order from the list until the budget is spent", True),
        ("Put every item in the cart", True),
        ("Do them one after the other", True),
        ("Do the first 20 orders", True),
        ("Send them all and stop at the first one that fails", True),
    ],
)
def test_requests_that_need_one_tab(task, one_tab):
    assert depends(task) is one_tab
