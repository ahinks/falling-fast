"""The session clock is fine enough that what comes after a moment reads as later."""

from __future__ import annotations

import time

from coarse_clock import as_windows_clock

from fallingfast import clock
from fallingfast.providers.base import StreamTiming


def test_on_windows_two_moments_a_few_milliseconds_apart_differ(monkeypatch):
    perf = time.perf_counter
    as_windows_clock(monkeypatch)
    monkeypatch.setattr(time, "perf_counter", perf)  # QueryPerformanceCounter: no steps
    monkeypatch.setattr(clock, "COARSE", True)
    now = clock.SessionClock()
    for _ in range(20):
        at = now.now()
        time.sleep(0.001)
        assert now.now() > at
    timing = StreamTiming()
    timing.mark_done()
    assert 0 <= now.from_mono(timing.done_at) <= now.now()  # the same clock
