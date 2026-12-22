"""Keys and card numbers an app shows in plain text stay out of what a model gets."""

from __future__ import annotations

import time
from io import BytesIO

import pytest
from PIL import Image

from fallingfast import veil
from fallingfast.config import Config
from fallingfast.elements import parse_table
from fallingfast.server.session import HEADER, Session

# Put together here, so no scanner takes them for real ones.
KEY = "sk" + "-proj-" + "a1B2c3D4e5F6g7H8i9J0"
CARD = "4111 1111 " + "1111 1111"


@pytest.mark.parametrize(
    "secret",
    [
        KEY,
        "ghp" + "_" + "a1B2c3D4e5F6g7H8i9J0k1",
        "AKIA" + "ABCDEFGH12345678",
        "xoxb" + "-1234567890-abcdefghij",
        CARD,
        CARD.replace(" ", ""),
        CARD.replace(" ", "-"),
        "3782 822463 " + "10005",
    ],
)
def test_a_key_or_card_number_is_masked_and_the_words_around_it_stay(secret):
    assert veil.mask(f"Use {secret} for the shop.") == f"Use {veil.MASK} for the shop."
    assert veil.mask(secret) == veil.MASK


def test_the_value_named_as_a_secret_is_masked():
    assert veil.mask("password: hunter2hunter2 ok") == f"password: {veil.MASK} ok"
    assert veil.value(dict(role="AXTextField", title="API key", value="abcd efgh 1234")) == "abcd efgh 1234"
    assert veil.value(dict(role="AXTextField", title="API key", value="abcdefgh1234")) == veil.MASK
    assert veil.value(dict(role="AXTextField", title="Search", value="abcdefgh1234")) == "abcdefgh1234"


@pytest.mark.parametrize(
    "text",
    [
        "Order 4111 1111 1111 1112",  # the check digit does not fit
        "Call +49 30 1234 5678 9012",
        "2026-12-22 10:15:30 1766398530123",
        "commit 5d3e51b7bd5b8569c40807efbfd6238d70c5f98",
        "sk-learn-tutorial-for-beginners",
        "Password: at least 8 characters",
        "550e8400-e29b-41d4-a716-446655440000",
        "Total 4,111,111.11 and 5555 rows",
        "Reset your password: https",
    ],
)
def test_ordinary_text_is_left_alone(text):
    assert veil.mask(text) == text


def picture(w=128, h=96):
    out = BytesIO()
    Image.new("RGB", (w, h), "white").save(out, "JPEG")
    return out.getvalue()


def table(seq, value, *, box=(10, 20, 60, 12), page=None):
    x, y, w, h = box
    return dict(
        table=f"t{seq}", frame_seq=seq, frame=[128, 96],
        elements=[
            dict(n=1, role="AXTextField", title="Key", value=value, x=x, y=y, w=w, h=h),
            dict(n=2, role="AXButton", title="Copy", x=90, y=20, w=20, h=12),
        ],
        **({"page": page} if page else {}),
    )  # fmt: skip


def at(frame, x, y):
    with Image.open(BytesIO(frame.jpeg)) as im:
        return im.convert("L").getpixel((x, y))


def session(**cfg):
    s = Session(Config(provider="fake", decider="local", **cfg), None)
    s.capabilities = ["ax.elements"]
    s.target_app = "Notes"
    s.clock.t0_mono -= 5
    return s


def test_the_picture_and_the_list_a_model_gets_hide_it():
    s = session()
    came = picture()
    s.media(HEADER.pack(1, 0.1, 1) + came)
    assert s.ring.newest().jpeg == came
    s.elements.receive(table(1, KEY))
    s.hide_secrets()
    f = s.ring.newest()
    assert at(f, 40, 26) < 140 and at(f, 100, 26) > 240 and at(f, 40, 60) > 240
    lines = " ".join(s.elements.latest.lines())
    assert KEY not in lines and veil.MASK in lines and '"Copy"' in lines
    assert KEY not in s.elements.latest.state_text()
    assert s.elements.latest.get(1)["value"] == KEY, "the client's own checks still see the real value"
    # The same picture again is no change, and is covered before its list comes.
    s.media(HEADER.pack(1, 0.2, 2) + came)
    f = s.ring.newest()
    assert not f.changed and at(f, 40, 26) < 140
    # Gone from the screen: the picture is as it came.
    s.elements.receive(table(2, "nothing here"))
    s.hide_secrets()
    assert s.ring.newest().jpeg == came


def test_a_whole_document_is_not_painted_over_and_it_can_be_turned_off():
    s = session()
    s.media(HEADER.pack(1, 0.1, 1) + picture())
    s.elements.receive(table(1, KEY, box=(0, 0, 128, 90)))
    s.hide_secrets()
    assert s.ring.newest().raw is None and KEY not in " ".join(s.elements.latest.lines())
    s = session(hide_secrets=False)
    s.media(HEADER.pack(1, 0.1, 1) + picture())
    s.elements.receive(table(1, KEY))
    s.hide_secrets()
    assert s.ring.newest().raw is None and KEY in " ".join(s.elements.latest.lines())


def test_a_web_pages_text_is_masked():
    t = parse_table(
        table(1, "x", page=dict(url="https://shop.example", title="Keys", text=f"Your key\n{KEY}\nCopy it"))
    )
    text = "\n".join(t.page.lines())
    assert KEY not in text and "Your key" in text and "Copy it" in text
    assert KEY in "\n".join(t.page.lines(hide=False))


@pytest.mark.parametrize(
    "text", ["1" * 6000, "4111 " * 1200, "sk-" * 2000, "password: " * 600, "a-" * 3000, "eyJ" * 2000]
)
def test_reading_a_long_page_takes_no_time(text):
    start = time.perf_counter()
    veil.mask(text)
    assert time.perf_counter() - start < 0.1
