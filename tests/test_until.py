"""`until`: the brain waits for the screen itself, with no model call."""

import asyncio
from io import BytesIO

import pytest
from PIL import Image, ImageDraw

from fallingfast.act.executor import Executor
from fallingfast.act.quartz import DryRunBackend
from fallingfast.brain import Brain, BrainConfig, until
from fallingfast.brain.prompt import system_prompt
from fallingfast.capture.ring import FrameRing
from fallingfast.clock import SessionClock
from fallingfast.commands import GUIDE_VERBS, MUTATING, Command, LineParser, Rejected, parse_line
from fallingfast.decide.fake import FakeDecider
from fallingfast.elements import ElementStore, ElementTable, Page
from fallingfast.providers.fake import FakeProvider
from fallingfast.safety.gate import SafetyGate
from fallingfast.safety.killswitch import KillSwitch
from fallingfast.types import DisplayGeometry, Frame

W, H = 640, 400
DISPLAY = DisplayGeometry(1, 0, 0, W, H, 1.0)


def jpeg(box=None) -> bytes:
    img = Image.new("RGB", (W, H), "white")
    if box:
        ImageDraw.Draw(img).rectangle(box, fill="black")
    out = BytesIO()
    img.save(out, "JPEG")
    return out.getvalue()


CARET = (100, 100, 101, 118)
WINDOW = (100, 80, 500, 320)


class Rig:
    def __init__(self, *turns, table=True, page=None, delay=0.0, **cfg):
        self.clock = SessionClock()
        self.ring = FrameRing()
        self.seq = 0
        self.backend = DryRunBackend()
        self.killswitch = KillSwitch()
        self.decider = FakeDecider({"risk": 0, "step_done": 0.9, "needs_replan": 0.9})
        self.provider = FakeProvider(script=[*turns, 'done "ok"\n'], delay_s=delay)
        self.elements = ElementStore() if table else None
        self.show()
        if table:
            self.table([], page=page)
        self.brain = Brain(
            provider=self.provider,
            decider=self.decider,
            ring=self.ring,
            executor=Executor(self.backend, self.clock, self.killswitch),
            gate=SafetyGate(self.decider),
            clock=self.clock,
            killswitch=self.killswitch,
            elements=self.elements,
            config=BrainConfig(
                **{
                    "max_turns": 4,
                    "dry_run": False,
                    "replan_check": False,
                    "verify_done": False,
                    "early_done_threshold": None,
                    "app_response_timeout_s": 0.05,
                    **cfg,
                }
            ),
            printer=lambda _: None,
        )

    def show(self, box=None):
        self.seq += 1
        self.ring.push(Frame(jpeg(box), W, H, self.clock.now(), display=DISPLAY), seq=self.seq)

    def table(self, names, page=None):
        rows = {
            n: {"role": "AXButton", "title": name, "x": 10, "y": 30 * n, "w": 80, "h": 20}
            for n, name in enumerate(names, 1)
        }
        if not rows and page is None:
            rows = {1: {"role": "AXButton", "title": "Cancel", "x": 10, "y": 10, "w": 80, "h": 20}}
        self.elements.put(ElementTable(f"t{self.seq}", self.seq, W, H, rows, page=page))

    def run(self, after=0.15, change=None):
        """Run the task; `change(rig)` happens `after` seconds in."""

        async def go():
            async def later():
                await asyncio.sleep(after)
                change(self)

            other = asyncio.create_task(later()) if change else None
            result = await self.brain.run("wait for it")
            if other:
                await other
            return result

        return asyncio.run(go())

    @property
    def posted(self):
        return [(e.kind, e.key) for e in self.backend.posted if e.kind != "sleep"]

    def context(self, turn):
        return self.provider.calls[turn]["messages"][-1].content


# ------------------------------------------------------------------ parsing


@pytest.mark.parametrize(
    "line, what, words, seconds",
    [
        ('until "Download complete" 120', "words", "Download complete", 120),
        ('until "Done"', "words", "Done", 60),
        ('until gone "Loading" 30s', "gone", "Loading", 30),
        ("until change 600", "change", "", 600),
        ("until change", "change", "", 60),
        ('until("Ready", 5)', "words", "Ready", 5),
    ],
)
def test_the_line_is_read(line, what, words, seconds):
    cmd = parse_line(line)
    assert isinstance(cmd, Command) and cmd.verb == "until", cmd
    assert cmd.args == {"what": what, "words": words, "s": seconds}
    assert "until" not in MUTATING and "until" in GUIDE_VERBS


def test_limits_and_prose():
    for bad in (
        "until change 601",
        "until change 0",
        'until "x" soon',
        'until "" 5',
        'until "open 5',
        "until gone Loading",
        "until Done 30",
    ):
        assert isinstance(parse_line(bad), Rejected), bad
    assert isinstance(parse_line('until "' + "x" * 121 + '"'), Rejected)
    for prose in ("until the page loads", "Until then I will wait", "until it is done"):
        assert parse_line(prose) is None, prose
    assert len(LineParser(width=10, height=10).feed('until "a" 5\n')) == 1


def test_both_prompts_offer_it():
    for prompt in (system_prompt(platform="linux"), system_prompt(browser=True)):
        assert 'until [gone] "words" S | until change S' in prompt
    assert "until change" not in system_prompt(guide=True, platform="macos")


# ------------------------------------------------------------------ waiting


def test_words_in_the_table_end_the_wait_without_a_model_call():
    rig = Rig('until "download  COMPLETE" 5\n')
    calls = []

    def arrive(r):
        calls.append((len(r.provider.calls), len(r.decider.calls)))
        r.show()
        r.table(["Download complete"])

    result = rig.run(0.3, arrive)
    assert result.status == "done" and result.turns == 2
    assert calls == [(1, 0)], "nothing asked a model while it waited"
    assert 'until "download  COMPLETE" 5 (ok, after' in rig.context(1)


def test_words_in_page_text_end_the_wait():
    rig = Rig('until "order has shipped" 5\n', page=Page(title="Shop", text="Packing"))
    result = rig.run(change=lambda r: r.table([], page=Page(title="Shop", text="Your order\nhas   shipped")))
    assert result.status == "done" and "(ok, after" in rig.context(1)


def test_gone_waits_for_the_words_to_leave():
    rig = Rig('until gone "Loading" 5\npress f5\n', page=Page(text="Loading results"))
    result = rig.run(change=lambda r: r.table([], page=Page(text="12 results")))
    assert result.status == "done" and ("key_down", "f5") in rig.posted
    assert "(ok, after" in rig.context(1)


def test_a_blank_page_does_not_count_as_gone():
    rig = Rig('until gone "Loading" 0.5\n', page=Page(text="Loading"))
    rig.run(change=lambda r: r.table([], page=Page()))
    assert "timed out after 0.5 s" in rig.context(1)


def test_another_tabs_title_is_not_on_the_page():
    tab = ElementTable("t", 1, W, H, {1: {"role": "browsertab", "title": "Inbox"}}, page=Page(text="x"))
    assert "inbox" not in until._texts(tab)


def test_a_small_change_is_ignored_and_a_large_one_noticed():
    rig = Rig("until change 0.6\n", table=False)
    rig.run(change=lambda r: r.show(CARET))
    assert "timed out after 0.6 s" in rig.context(1)
    rig = Rig("until change 5\npress f5\n", table=False)
    rig.run(change=lambda r: r.show(WINDOW))
    assert "(ok, after" in rig.context(1) and ("key_down", "f5") in rig.posted


def test_the_windows_of_a_picture_that_are_not_known_yet_are_no_change():
    def tell(rig, windows):
        rig.ring.newest().meta.update(windows=windows, meta_received=True)

    rig = Rig("until change 5\n", table=False)
    tell(rig, ["Notes"])
    changed = until._Change(rig.brain)
    assert not changed()
    rig.show()
    assert not changed() and not changed(), "the same picture, its windows still to come"
    tell(rig, ["Notes"])
    assert not changed()
    rig.show()
    assert not changed()
    tell(rig, ["Notes", "Save as"])
    assert changed(), "read again once they are there"
    # A client that never says which windows are open.
    rig = Rig("until change 5\n", table=False)
    changed = until._Change(rig.brain)
    assert not changed()
    rig.show(WINDOW)
    assert changed()


def test_a_clock_in_page_text_is_not_a_change():
    rig = Rig("until change 0.5\n", page=Page(text="Now 12:00:01. Waiting"))
    rig.run(change=lambda r: r.table([], page=Page(text="Now 12:00:02. Waiting")))
    assert "timed out" in rig.context(1)
    rig = Rig("until change 5\n", page=Page(text="Waiting"))
    rig.run(change=lambda r: r.table([], page=Page(text="Ready")))
    assert "(ok, after" in rig.context(1)


def test_a_timeout_drops_the_rest_and_says_so():
    rig = Rig('until "never" 0.2\npress f5\ndone "it came"\n')
    result = rig.run()
    assert result.summary == "ok" and result.turns == 2 and not rig.posted
    seen = rig.context(1)
    assert 'until "never" 0.2 timed out after 0.2 s. The lines after it did not run.' in seen


def test_after_a_wait_nothing_aims_at_the_old_picture():
    rig = Rig('until change 5\npress f5\nclick 50 50\ntype "x"\ndone "no"\n')
    result = rig.run(change=lambda r: r.show(WINDOW))
    assert rig.posted == [("key_down", "f5"), ("key_up", "f5")]
    assert result.summary == "ok" and "click 50 50 and the lines after it did not run" in rig.context(1)


def test_words_already_there_keep_the_click():
    rig = Rig('until "Cancel" 5\nclick 50 50\n')
    rig.run()
    assert any(kind == "mouse_down" for kind, _ in rig.posted)


@pytest.mark.parametrize("line", ['until "Done" 5', 'until gone "Done" 5'])
def test_a_picture_only_session_cannot_read_words(line):
    rig = Rig(f"{line}\npress f5\n", table=False)
    result = rig.run()
    assert result.status == "done" and not rig.posted
    assert "the words cannot be read here, use until change SECONDS" in rig.context(1)


@pytest.mark.parametrize("how", ["stop", "user", "words"])
def test_stop_and_new_words_end_it_at_once(how):
    rig = Rig("until change 30\npress f5\n", table=False)

    def act(r):
        if how == "stop":
            r.killswitch.trigger("user")
        elif how == "user":
            r.brain.interrupt("user input")
        else:
            r.brain.added.put("use the blue one")

    began = rig.clock.now()
    result = rig.run(0.2, act)
    assert rig.clock.now() - began < 5 and not rig.posted
    assert result.status == ("stopped" if how == "stop" else "done")
    if how == "words":
        assert "use the blue one" in rig.context(1)


def test_the_wait_does_not_use_up_the_task_time():
    rig = Rig('until "never" 2.5\n', max_seconds=2)  # room for a slow computer
    result = rig.run()
    assert result.status == "done" and result.turns == 2


def test_the_time_limit_of_the_session_moves_on_too():
    async def go():
        rig = Rig('until "never" 2.5\n')
        async with asyncio.timeout(2) as limit:
            until.TIME_LIMIT.set(limit)
            return await rig.brain.run("t")

    assert asyncio.run(go()).status == "done"


def test_six_in_a_task_and_no_more():
    rig = Rig('until "Cancel" 1\n' * 7 + "press f5\n")
    rig.run()
    assert "at most 6 until lines in one task" in rig.context(1) and not rig.posted


def test_dry_run_plans_it_and_does_not_wait():
    rig = Rig('until "never" 600\npress f5\n', dry_run=True)
    began = rig.clock.now()
    rig.run()
    assert rig.clock.now() - began < 5
    assert 'until "never" 600 (ok, simulated)' in rig.context(1) and ("key_down", "f5") in rig.posted


def test_an_expected_change_is_not_a_stale_plan():
    """The mid-stream check would ask the decider and drop what follows."""
    rig = Rig("until change 5\npress f5\n", table=False, replan_check=True)

    def change(r):
        r.show(WINDOW)

    rig.run(change=change)
    assert ("key_down", "f5") in rig.posted
    assert [c["questions"] for c in rig.decider.calls] == [["risk"]], "only the f5 line was judged"


def test_a_task_that_waited_is_not_offered_for_keeping():
    from fallingfast.tasks.learned import Recorder

    rig = Rig('until "Cancel" 1\n')
    recorder = rig.brain.recording = Recorder("wait for it", "Browser", True)
    rig.run()
    assert not recorder.usable


def test_a_browser_task_waits_and_the_browser_is_sent_nothing(tmp_path, monkeypatch):
    from test_browser_from_the_tray import ask, open_hub
    from test_server import send

    async def go():
        async with open_hub(tmp_path, monkeypatch, 'until "Ready now" 5\ndone "ready"') as (hub, _, browser):
            hub.cfg.max_seconds = 0.4  # less than the wait below
            async with browser() as tabs:

                async def page(text):
                    await tabs.look()
                    table = dict(table=f"t{tabs.seq}", frame_seq=tabs.seq, frame=[128, 96], elements=[])
                    await send(tabs.ws, "ax.elements", **table, page={"title": "Job", "text": text})

                await page("Working")
                await ask(tabs, "tell me when it is ready")
                await tabs.until("computer.label.updated", label="Thinking")
                await asyncio.sleep(0.6)
                assert tabs.all("task.updated")[-1]["state"] == "active"
                await page("Ready now")
                over = await tabs.ended()
                assert over["state"] == "done", over
                sent = [c["line"] for b in tabs.all("computer.commands") for c in b["cmds"]]
                assert sent == ['done "ready"']

    asyncio.run(go())


def test_a_task_that_asks_for_no_wait_waits_a_short_time_only(monkeypatch):
    """`until change 600` on a finished page stood still for ten minutes."""
    monkeypatch.setattr(until, "UNASKED_S", 0.2)
    rig = Rig("until change 600\n")
    result = asyncio.run(asyncio.wait_for(rig.brain.run("who wrote the last quote, and when was that person born"), 5))
    assert result.status == "done"
    assert "timed out after 0.2 s" in rig.context(1) and "does not ask to wait" in rig.context(1)


@pytest.mark.parametrize(
    "task, asks",
    [
        ("wait for the upload", True),
        ("tell me when the build is done", True),
        ("press Send once the file is there", True),
        ("when it says Ready, press Start", True),
        ("when and where was that person born", False),
        ("read the price", False),
    ],
)
def test_which_tasks_ask_to_wait(task, asks):
    assert bool(until._ASKED.search(task)) == asks
