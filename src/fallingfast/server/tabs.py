"""Starts and stops the other tabs of a long list (brain/split.py has the list).

The session that got the job stays in charge: its task is the only one the user
sees, its usage counts every tab, its yes for a Book button holds in all of them,
and its end is theirs. A tab that stops for any reason gives its items back.
"""

from __future__ import annotations

import asyncio
from contextlib import suppress

from websockets.exceptions import ConnectionClosed

from ..brain.split import MOST, Plan, Seat, Share


def begin(lead, b, plan: Plan, provider, decider, user) -> Seat:
    """Share out `plan`; the first tab goes on at once."""
    lead.tabs = Tabs(lead, b, Share(plan), (provider, decider, user))
    return lead.tabs.share.lead


class Tabs:
    def __init__(self, lead, b, share: Share, how: tuple) -> None:
        self.lead, self.b, self.share, self.how = lead, b, share, how
        self.parts: list = []
        self.asking = asyncio.Lock()
        self.jobs: list[asyncio.Task] = []
        share.lead.disband = self.disband
        self.starting = asyncio.create_task(self.start())

    async def start(self) -> None:
        for _ in range(MOST - 1):
            if len(self.share.free) < MOST:
                break
            try:
                tab = await self.lead.part(self.lead, self.b.task)
            except ConnectionClosed:
                break
            if tab is None:
                break
            try:
                seat = tab.start_part(self.lead, self.b.task, self.share, self.b, *self.how)
            except Exception as exc:  # it took another task meanwhile, or has no model
                self.b._log("no_tab", why=type(exc).__name__)
                break
            self.parts.append(tab)
            self.jobs.append(asyncio.create_task(self.follow(tab, seat)))
        if self.jobs:
            with suppress(ConnectionClosed):
                await self.lead.emit("say", text=f"This is a long list: {len(self.jobs) + 1} tabs do it now.")
        else:
            self.b.share_out = None  # no other helper: not asked again in this job

    async def follow(self, tab, seat: Seat) -> None:
        try:
            await asyncio.wait([tab.job])
        finally:
            self.share.leave(seat.tab)
            self.b.items.repeat.count += seat.count() if seat.count else 0
            self.parts.remove(tab)
            tab.part_of = tab.follower = None

    async def disband(self) -> list[str]:
        """Stop the other tabs; what they had open comes back by name."""
        await self.end()
        half, self.share.half = self.share.half, []
        return half

    async def end(self) -> None:
        self.starting.cancel()
        await asyncio.gather(self.starting, return_exceptions=True)
        await asyncio.gather(*(tab.stop() for tab in list(self.parts)), return_exceptions=True)
        await asyncio.gather(*self.jobs, return_exceptions=True)
        if self.lead.tabs is self:
            self.lead.tabs = None
