"""Steps a long job repeats: when they are done without the model, and every
surprise that hands the page back to it. A synthetic order desk, no model service."""

import re

import pytest

from fallingfast.brain.items import Items
from fallingfast.brain.repeat import BY_APP, CHECK_EVERY, RULES, TIMES, Repeat
from fallingfast.commands import parse_line
from fallingfast.config import load_config
from fallingfast.elements import parse_table
from test_learned import el
from test_long_jobs import Desk, at_the_desk
from test_protocol_spec import jpeg

HOST = "https://desk.example"
CODES = ["K7QXA", "9VZ2W", "M3RTB", "76EHJ", "QW8PL", "Z2XCV", "H5NMD", "T4YUK", "B8GFR", "X6SWE", "P9LKJ", "C3VBN"] * 3
NAMES = ["Ana", "Ben", "Cleo", "Dora", "Emil", "Finn", "Gus", "Hana", "Ida", "Jon", "Kai", "Lea"] * 3
WORDS = ["two mugs", "a jug", "six plates", "one vase", "ten bowls", "red cups"] * 6


def screen(url, title, text, controls, **page):
    return parse_table(
        dict(
            table="t1",
            frame_seq=1,
            frame=[1280, 800],
            elements=controls,
            page=dict(url=url, title=title, text=text, **page),
        )
    )


class Site:
    """Orders to book, then close with the code the page gives, then the next."""

    total = 30

    def __init__(self):
        self.closed, self.gone = 0, set()

    def list(self, *, top="", row=lambda k: "open", links=None, extra=(), **page):
        links = links or [f"Order {k}" for k in range(1, self.total + 1) if k not in self.gone]
        controls = [el(i, "AXLink", name) for i, name in enumerate(links, 1)]
        rows = [
            f"#{i} | {'closed' if int(name.split()[1]) <= self.closed else row(int(name.split()[1]))} |"
            for i, name in enumerate(links, 1)
        ]
        text = "\n".join(
            [top or f"{self.total - self.closed} of {self.total} orders are open.", "Order | Status |", *rows]
        )
        return screen(f"{HOST}/", "Order desk", text, [*controls, *extra], **page)

    def form(self, k):
        text = f"#1\nHi, {NAMES[k]} here: {WORDS[k]} please.\nCustomer #2\n#3"
        controls = [el(1, "AXLink", "All orders"), el(2, "AXTextField", "Customer"), el(3, "AXButton", "Book")]
        return screen(f"{HOST}/order/{k}", f"Order {k}", text, controls)

    def booked(self, k, *, said="Booked.", codes=None, extra=(), field="Confirmation code", **page):
        codes = codes or [CODES[k]]
        text = "\n".join(
            [
                f"#1\nHi, {NAMES[k]} here: {WORDS[k]} please.",
                *(f"{said} Confirmation code: {c}" for c in codes),
                "#2 #3",
            ]
        )
        controls = [
            el(1, "AXLink", "All orders"),
            el(2, "AXTextField", field),
            el(3, "AXButton", "Close order"),
            *extra,
        ]
        return screen(f"{HOST}/order/{k}", f"Order {k}", text, controls, **page)


class Job:
    """The model of a job, and what was asked of it."""

    def __init__(self):
        self.site, self.repeat, self.finished = Site(), Repeat(), {}

    def page(self, table, reply, clean=True):
        """One turn. The lines done without the model, or None."""
        view = self.repeat.look(table)
        known = self.repeat.lines(view, self.finished)
        lines = known or reply.splitlines()
        cmds = [parse_line(line, width=1280, height=800, elements=table) for line in lines]
        if known:
            self.repeat.did(view, cmds, clean)
        else:
            self.repeat.model_did(view, cmds, clean)
        for c in cmds:
            if c.verb == "item":
                self.finished[c.args["name"]] = True
        return known

    def list_reply(self, k):
        """Order k is closed: write it down, open the next."""
        return f'item "Order {k}" done "code {CODES[k]}"\npress #{k + 1}'

    def order(self, k):
        """Order k from its form to the list. What each of the two later pages did."""
        self.page(self.site.form(k), f'type #2 "{NAMES[k]}"\npress #3', clean=False)  # Book asked
        code = self.page(self.site.booked(k), f'type #2 "{CODES[k]}"\npress #3')
        self.site.closed = k
        return code, self.page(self.site.list(), self.list_reply(k))

    def upto(self, k):
        self.page(self.site.list(), "press #1")
        for i in range(1, k + 1):
            self.order(i)
        return self

    def at_booked(self, k):
        self.page(self.site.form(k), f'type #2 "{NAMES[k]}"\npress #3', clean=False)

    def at_list(self, k):
        self.at_booked(k)
        self.page(self.site.booked(k), f'type #2 "{CODES[k]}"\npress #3')
        self.site.closed = k


@pytest.fixture
def job():
    return Job().upto(5)


def model(job, table):
    """The page goes to the model."""
    return job.repeat.lines(job.repeat.look(table), job.finished) is None


# ------------------------------------------------------------- what it learns


def test_after_three_times_it_copies_the_code_and_opens_the_next():
    job = Job()
    job.page(job.site.list(), "press #1")
    done = [job.order(k) for k in range(1, 9)]
    assert all(d == (None, None) for d in done[:TIMES])
    assert done[TIMES] == ([f'type #2 "{CODES[4]}"', "press #3"], None), "the first order came another way"
    for k, (code, listed) in enumerate(done[TIMES + 1 :], TIMES + 2):
        assert code == [f'type #2 "{CODES[k]}"', "press #3"]
        assert listed == [f'item "Order {k}" done "code {CODES[k]}"', f"press #{k + 1}"]
    assert job.repeat.told() == "9 steps needed no model."


def test_the_page_that_needs_reading_is_never_learned(job):
    assert model(job, job.site.form(6))


def test_one_that_opens_addresses(job):
    job = Job()
    job.list_reply = lambda k: f'item "Order {k}" done\nopen "{HOST}/order/{k + 1}"'
    job.upto(5)
    job.at_list(6)
    assert job.page(job.site.list(), "") == ['item "Order 6" done', f'open "{HOST}/order/7"']


def test_every_tenth_time_the_model_does_it_and_a_difference_forgets():
    job = Job().upto(3)
    codes = [job.order(k)[0] for k in range(4, 4 + CHECK_EVERY)]
    assert [bool(c) for c in codes] == [True] * (CHECK_EVERY - 1) + [False]
    for k in range(14, 23):
        assert job.order(k)[0]
    job.at_booked(23)
    table = job.site.booked(23)
    assert job.page(table, f'type #2 "{CODES[23].lower()}"\npress #3') is None
    job.at_booked(24)
    assert model(job, job.site.booked(24))


# ----------------------------------------------- surprises go to the model


@pytest.mark.parametrize(
    "surprise",
    [
        dict(said="Grey is sold out, so blue was booked."),
        dict(codes=[CODES[6], CODES[7]]),
        dict(codes=["not yet"]),
        dict(codes=["A1"]),
        dict(extra=[el(4, "AXButton", "Report a problem")]),
        dict(extra=[el(4, "AXButton", "OK", dialog="Is this right?")]),
        dict(picture=True),
        dict(field="Password"),
    ],
    ids=["sold out", "two codes", "words for a code", "short code", "new button", "dialog", "picture", "secret field"],
)
def test_a_booked_page_that_is_not_like_the_others(job, surprise):
    job.at_booked(6)
    assert model(job, job.site.booked(6, **surprise))


@pytest.mark.parametrize(
    "surprise",
    [
        dict(top="The desk closes in five minutes."),
        dict(row=lambda k: "on hold" if k == 7 else "open"),
        dict(links=[f"Order {k}" for k in range(1, 31) if k != 7]),
        dict(links=[f"Order {k}" for k in [*range(1, 31), 7]]),
        dict(extra=[el(40, "AXButton", "Close all")]),
    ],
    ids=["notice", "next is on hold", "next is missing", "next is there twice", "new button"],
)
def test_a_list_that_is_not_like_the_others(job, surprise):
    job.at_list(6)
    assert model(job, job.site.list(**surprise))


def test_the_next_one_is_closed_already(job):
    job.at_list(6)
    job.site.closed = 7
    assert model(job, job.site.list())


def test_a_number_that_was_always_the_same_is_news():
    job = Job()
    was = job.site.list
    late = lambda k: f"{30 - k} of 30 orders are open. {3 if k == 7 else 0} are late."  # noqa: E731
    job.site.list = lambda: was(top=late(job.site.closed))
    job.upto(5)
    assert all(job.order(6))
    assert job.order(7) == ([f'type #2 "{CODES[7]}"', "press #3"], None)


def test_the_end_of_the_list(job):
    for k in range(6, 30):
        job.order(k)
    job.at_list(30)
    assert model(job, job.site.list())


# ------------------------------------------------- what is not to be learned


def test_a_page_where_something_was_asked_or_failed():
    job = Job()
    job.page(job.site.list(), "press #1")
    for k in range(1, 8):
        job.at_booked(k)
        assert job.page(job.site.booked(k), f'type #2 "{CODES[k]}"\npress #3', clean=False) is None
        job.site.closed = k
        job.page(job.site.list(), job.list_reply(k))


def test_a_failure_after_a_known_step_forgets_it(job):
    job.at_booked(6)
    assert job.page(job.site.booked(6), "")
    job.repeat.failed()
    job.site.closed = 6
    job.page(job.site.list(), job.list_reply(6))
    job.at_booked(7)
    assert model(job, job.site.booked(7))


def test_a_known_step_that_changes_nothing_is_not_done_again(job):
    job.at_booked(6)
    assert job.page(job.site.booked(6), "")
    assert model(job, job.site.booked(6))


def test_a_choice_between_two_buttons_is_the_models():
    """Three times Approve is not a reason to approve the fourth."""
    job = Job()
    both = [el(3, "AXButton", "Approve"), el(4, "AXButton", "Reject")]
    for k in range(1, 8):
        text = f"Request {k}\nFrom {NAMES[k]}: {WORDS[k]}\n#3 #4"
        page = screen(f"{HOST}/request/{k}", f"Request {k}", text, both)
        assert job.page(page, "press #3") is None
        listed = screen(f"{HOST}/", "Requests", f"{30 - k} left", [el(1, "AXLink", "Next request")])
        job.page(listed, f'item "Request {k}" done\npress #1')


def test_a_model_that_picks_from_the_list_keeps_picking():
    job = Job()
    job.page(job.site.list(), "press #1")
    order = [1, 2, 3, 5, 6, 7, 8, 9]
    for k, then in zip(order, [*order[1:], 10], strict=True):
        job.at_booked(k)
        job.page(job.site.booked(k), f'type #2 "{CODES[k]}"\npress #3')
        job.site.closed = k
        known = job.page(job.site.list(), f'item "Order {k}" done "code {CODES[k]}"\npress #{then}')
        assert known is None


@pytest.mark.parametrize(
    ("task", "learns"),
    [("close all orders", True), ("close the orders over 100 euro", False), ("nur Aufträge über 100 Euro", False)],
)
def test_a_list_that_says_more_about_each_item(task, learns):
    """The first eight are over 100 by chance: only a request for all of them goes on by itself, and later."""
    job = Job()
    was = job.site.list
    job.site.list = lambda: was(row=lambda k: f"open | {100 + 7 * k} euro")
    job.repeat.again(task)
    job.page(job.site.list(), "press #1")
    lists = [bool(job.order(k)[1]) for k in range(1, 12)]
    assert not any(lists[:5]) and any(lists[5:]) is learns


def test_words_the_person_added_start_it_afresh(job):
    count = job.repeat.count
    job.repeat.forget("close all orders")
    job.at_booked(6)
    assert model(job, job.site.booked(6)) and job.repeat.count == count


def test_taking_the_job_up_again_looks_first_and_still_knows(job):
    items = Items()
    items.repeat = job.repeat
    items.repeat.again("close all orders")
    job.page(job.site.list(), "press #6")
    assert all(job.order(6)[:1])


# --------------------------------------------------------- a whole session


class Orders(Desk):
    """The desk of `Site` behind a browser extension."""

    total = 12

    def __init__(self, folder):
        super().__init__(folder)
        self.site, self.at, self.stage, self.closed, self.query = Site(), 0, "list", [], ""
        self.site.total = self.total
        self.url = HOST + "/"

    def table(self):
        if self.stage == "list":
            return self.site.list()
        return self.site.form(self.at) if self.stage == "form" else self.booked_page()

    def booked_page(self):
        return self.site.booked(self.at)

    def controls(self):
        table = self.table()
        self.url = table.page.url
        return [dict(e, n=n) for n, e in table.elements.items()], table.page.text

    def look(self):
        # Every page looks different, or a step "had no visible effect".
        self.looks = getattr(self, "looks", 0) + 1
        with pytest.MonkeyPatch.context() as m:
            m.setattr("test_learned.jpeg", lambda: jpeg(color=["white", "black", "gray"][self.looks % 3]))
            super().look()

    async def send(self, message):
        was = len(self.lines)
        await super().send(message)
        for line in self.lines[was:]:
            if line.startswith("press"):
                self.press(int(line.split("#")[1]))
                self.look()

    def press(self, n):
        if self.stage == "list":
            self.at, self.stage = n, "form"
        elif self.stage == "form" and n == 3:
            self.stage = "booked"
        elif self.stage == "booked" and n == 3:
            self.closed.append((self.at, self.query))
            self.site.closed, self.stage = self.at, "list"

    def think(self):
        """What a model that reads the page would write."""
        k = self.at
        if self.stage == "list":
            if k == self.total:
                return f'item "Order {k}" done "code {CODES[k]}"\ndone "All closed"'
            return (f'item "Order {k}" done "code {CODES[k]}"\n' if k else "") + f"press #{k + 1}"
        said = NAMES[k] if self.stage == "form" else CODES[k]
        return f'type #2 "{said}"\npress #3'


def thinks(desk, planner):
    stream = planner.stream

    def reads(*args, **kwargs):
        planner.scripts = [desk.think()]
        return stream(*args, **kwargs)

    planner.stream = reads


def run(tmp_path, monkeypatch, check, desk=Orders, **cfg):
    async def play(desk, planner):
        for name, value in cfg.items():
            setattr(desk.session.cfg, name, value)
        thinks(desk, planner)
        done = await desk.ask("close all orders")
        await check(desk, planner, done)

    at_the_desk(tmp_path, monkeypatch, play, "", desk=desk)


ALL = [(k, CODES[k]) for k in range(1, 13)]


def test_a_whole_job_asks_the_model_less_and_does_the_same(tmp_path, monkeypatch):
    async def check(desk, planner, done):
        assert done["state"] == "done" and desk.closed == ALL
        # 37 pages: 12 forms, 12 codes, 13 lists.
        known = 37 - len(planner.calls)
        assert known >= 14
        note = desk.session.tasks.notes(next(iter(desk.session.user_tasks)))[-1]
        assert f"{known} steps needed no model" in note and "12 items done" in note
        assert len(desk.asked()) == 1, "one yes for Book, as without it"
        rules, page = ([str(call["messages"][i].content) for call in planner.calls] for i in (0, 1))
        assert not any(BY_APP in r for r in rules[:8]) and RULES in rules[-1], "said where no page can write it"
        assert not any(BY_APP in p for p in page[:8]) and f'"{CODES[11]}" (ok, {BY_APP})' in page[-1]

    run(tmp_path, monkeypatch, check)


def test_turned_off_every_page_goes_to_the_model(tmp_path, monkeypatch):
    async def check(desk, planner, done):
        assert desk.closed == ALL and len(planner.calls) == 37

    run(tmp_path, monkeypatch, check, repeat_steps=False)


def test_a_known_step_is_judged_like_any_other(tmp_path, monkeypatch):
    """A Close button that says it pays asks, though the step was known."""

    class Turns(Orders):
        def booked_page(self):
            page = self.site.booked(self.at)
            if self.at == 8:
                page.elements[3]["help"] = "Pay now and close"
            return page

    async def check(desk, planner, done):
        asked = desk.asked()
        assert len(asked) == 2 and "Close order" in asked[1]
        assert [k for k, _ in desk.closed] == list(range(1, 13))

    run(tmp_path, monkeypatch, check, desk=Turns)


def test_the_model_is_told_that_the_steps_of_the_app_went_through(tmp_path, monkeypatch):
    """A small model wrote `failed` for 27 orders: "closed by an automatic step that I did not see"."""

    async def check(desk, planner, done):
        pages = [str(call["messages"][1].content) for call in planner.calls]
        told = [p for p in pages if "Falling Fast did the last steps" in p]
        assert told and all(re.search(r'The list now shows "Order \d+" as: closed', p) for p in told)
        assert not any("wrote no item line" in p for p in told)

    run(tmp_path, monkeypatch, check)


def test_the_last_one_counts_too_when_the_model_only_says_done(tmp_path, monkeypatch):
    class Quiet(Orders):
        def think(self):
            return re.sub(r"item .*\n", "", super().think())

    async def check(desk, planner, done):
        assert done["state"] == "done" and desk.closed == ALL
        note = desk.session.tasks.notes(next(iter(desk.session.user_tasks)))[-1]
        assert "12 items done" in note and "Order 12: closed" in note

    run(tmp_path, monkeypatch, check, desk=Quiet)


def test_the_setting(monkeypatch):
    assert load_config().repeat_steps
    monkeypatch.setenv("FALLINGFAST_REPEAT_STEPS", "0")
    assert not load_config().repeat_steps


class Silent(Job):
    """A model that never writes that an order is finished: the list shows it."""

    def __init__(self):
        super().__init__()
        self.items = Items()
        self.finished = self.items.seen

    def page(self, table, reply, clean=True):
        view = self.repeat.look(table)
        known = self.repeat.lines(view, self.finished)
        cmds = [parse_line(x, width=1280, height=800, elements=table) for x in known or reply.splitlines()]
        for c in cmds:
            if (left := self.repeat.leaves(view, c)) and self.items.saw(*left):
                self.repeat.shown(left[0])
        (self.repeat.did if known else self.repeat.model_did)(view, cmds, clean)
        return known

    def list_reply(self, k):
        return f"press #{k + 1}"


def test_the_list_shows_what_the_model_does_not_say():
    job = Silent().upto(4)
    assert job.items.seen == {f"Order {k}": (True, f"closed ({NAMES[k]}, {CODES[k]})") for k in (1, 2, 3, 4)}
    code, after = job.order(5)
    assert code == [f'type #2 "{CODES[5]}"', "press #3"] and after == ["press #6"]
    assert "Order 5" in job.items.seen, "counted on a turn without the model too"


def test_a_row_that_did_not_change_is_no_finished_item():
    job = Silent().upto(5)
    job.at_booked(6)
    job.page(job.site.booked(6), f'type #2 "{CODES[6]}"\npress #3')  # Close did nothing: closed stays 5
    assert job.page(job.site.list(), "press #6") is None and job.repeat.why == "the list does not show it finished"
    assert "Order 6" not in job.items.seen


def test_looking_at_an_item_does_not_finish_it():
    job = Silent()
    job.page(job.site.list(), "press #1")
    job.page(job.site.form(1), "press #1")  # back, by the link
    job.site.closed = 1  # its row says "read" now, or somebody else closed it
    job.page(job.site.list(), "press #2")
    assert not job.items.seen


def test_opening_the_same_one_again_does_not_finish_it():
    job = Silent()
    job.page(job.site.list(), "press #1")
    job.page(job.site.form(1), f'type #2 "{NAMES[1]}"\npress #3')
    job.site.closed = 1
    job.page(job.site.list(), "press #1")
    assert not job.items.seen


def test_its_own_line_counts_when_it_comes_late():
    items = Items()
    assert items.saw("Order 1", "closed") and not items.saw("Order 1", "closed")
    assert items.add("Order 1", True, "K7QXA") == "" and items.seen["Order 1"] == (True, "K7QXA")
    assert "finished before" in items.add("Order 1", True, "K7QXA")
