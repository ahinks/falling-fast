"""The app is called by its name as people say it: two words, or one."""

import pytest

from fallingfast.audio.utterance import is_stop
from fallingfast.decide.local import IMPERATIVE


@pytest.mark.parametrize("name", ["Falling Fast", "fallingfast"])
def test_the_name_is_understood_as_said(name):
    assert is_stop(f"Hey {name}, stop.")
    assert is_stop(f"stop {name}")
    assert IMPERATIVE.search(f"{name}, my notes")
