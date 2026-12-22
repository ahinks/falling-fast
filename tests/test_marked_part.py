"""A request about a part of the screen the user marked: the model sees that part alone."""

import asyncio
from io import BytesIO

import pytest
from PIL import Image

from fallingfast import instant
from fallingfast.server.session import _part

from test_instant import client, send, until
from test_until import H, W, Rig


def rig(*turns, box=(10, 20, 110, 70), **cfg):
    r = Rig(*turns, **cfg)
    r.brain.marked = lambda frame: box
    return r


def images(r):
    return [call["images"] for call in r.provider.calls]


def test_the_first_turn_has_the_part_and_nothing_else():
    r = rig('note "seen"\n')
    r.run()
    assert images(r)[0] == 1 and images(r)[1] == 1  # the part, then the screen as always
    first = r.context(0)
    assert "marked the part" in first and "(10, 20, 110, 70)" in first
    assert "No screenshot this turn" in first and "Cancel" not in first  # nor the list of controls
    assert "marked the part" not in r.context(1) and "Cancel" in r.context(1)


def test_a_click_planned_from_the_part_does_not_run():
    r = rig("click 50 40\n", "click 50 40\n")
    r.run()
    assert "saw only the marked part" in r.context(1)
    assert len([p for p in r.posted if p[0] == "mouse_down"]) <= 1  # the second click saw the screen


def test_to_see_the_rest_costs_one_picture():
    r = rig(f"inspect 0 0 {W} {H}\n")
    r.run()
    assert images(r) == [1, 1]


def test_a_part_that_is_somewhere_else_is_said():
    r = rig('note "seen"\n', box=None)
    r.run()
    assert images(r)[0] == 1 and "not in this screenshot" in r.context(0) and "Cancel" in r.context(0)


class F:
    width, height = 1000, 500
    meta = {"region": [100, 50, 2000, 1000]}


@pytest.mark.parametrize(
    "part, box",
    [
        ((300, 250, 200, 100), (100, 100, 200, 150)),
        ((0, 0, 300, 250), (0, 0, 100, 100)),  # hangs out at the top left
        ((2000, 1000, 900, 900), (950, 475, 1000, 500)),
        ((5000, 0, 100, 100), None),
        ((300, 250, 2, 2), None),
    ],
)
def test_global_points_become_pixels_of_the_frame(part, box):
    assert instant.part_in_frame(dict(zip("xywh", part)), F, {}) == box


def test_a_frame_without_a_place_has_no_part():
    class Bare(F):
        meta = {}

    assert instant.part_in_frame({"x": 0, "y": 0, "w": 9, "h": 9}, Bare, {}) is None


@pytest.mark.parametrize("bad", [{}, 5, {"x": 1, "y": 1, "w": 0, "h": 5}, {"x": 1, "y": 1, "w": float("nan"), "h": 5}])
def test_a_wrong_region_is_refused(bad):
    with pytest.raises(ValueError, match="invalid region"):
        _part(bad)


def test_the_words_go_to_the_model_even_when_they_name_a_shortcut(monkeypatch):
    from fallingfast.server.session import Session

    marked = []

    async def plan(self, b, t, routine=None):
        marked.append((t.title, b.marked(self.ring.newest())))

    monkeypatch.setattr(Session, "plan", plan)
    monkeypatch.setattr("fallingfast.server.session.get_provider", lambda *a, **kw: object())
    monkeypatch.setenv("OPENAI_API_KEY", "test-key")  # stand-in planner: no real key

    async def run():
        async with client("dry-run", decider="fake") as (ws, s):
            await send(ws, "input.text.append", text="scroll down", region={"x": 110, "y": 60, "w": 20, "h": 10})
            for _ in range(100):
                if marked:
                    break
                await asyncio.sleep(0.01)
            await send(ws, "input.text.append", text="and", add=True, region={"x": 1, "y": 1, "w": 2, "h": 2})
            await until(ws, "error", message="Invalid event or busy session")

    asyncio.run(run())
    assert marked[0][0] == "scroll down" and marked[0][1][:2] == (20, 20)


def test_the_part_is_the_right_picture():
    from fallingfast.brain.loop import _crop
    from fallingfast.types import Frame

    buf = BytesIO()
    whole = Image.new("RGB", (200, 100), "white")
    whole.paste("black", (100, 0, 200, 100))
    whole.save(buf, "JPEG", quality=95)
    crop = _crop(Frame(buf.getvalue(), 200, 100, 0.0), (120, 10, 180, 60))
    got = Image.open(BytesIO(crop.jpeg))
    assert got.size == (crop.width, crop.height) == (240, 200)
    assert max(got.convert("L").tobytes()) < 20
