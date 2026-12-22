"""Session-only routine lookup and gated replay. The client owns its local files."""

from __future__ import annotations

from ..brain.loop import RunResult
from ..clock import ActionTiming
from ..tasks.learned import APP, SLOW_S, Bound, Replay, signature
from ..tasks.routines import Routine, RoutineError
from .dispatch import recoverable


def _key(name: str) -> str:
    return " ".join(name.split()).casefold()


MAX_ROUTINES = 32


def catalog(data: dict) -> dict[str, Routine]:
    rows = data.get("routines")
    if not isinstance(rows, list):
        raise RoutineError("routines: expected a list of named routines")
    if len(rows) > MAX_ROUTINES:
        raise RoutineError(f"routines: at most {MAX_ROUTINES} named routines (this set has {len(rows)})")
    result = {}
    first: dict[str, int] = {}
    for position, row in enumerate(rows, 1):
        where = f"routine {position}"
        if not isinstance(row, dict) or set(row) != {"name", "plan"}:
            raise RoutineError(f"{where}: expected exactly name and plan")
        name = row["name"]
        if not isinstance(name, str) or not name.isprintable() or not _key(name):
            raise RoutineError(f"{where}: the name must be printable text with at least one word")
        if len(name) > 80:
            raise RoutineError(f"{where}: the name is {len(name)} characters; at most 80")
        key = _key(name)
        if key in first:
            raise RoutineError(f"{where} ({name!r}): the name is already used by routine {first[key]}")
        first[key] = position
        result[key] = Routine.read(row["plan"], where=f"{where} ({name!r})")
    return result


def match(routines: dict[str, Routine], text: str, *, exact: bool = False) -> Routine | None:
    verb, _, name = _key(text).partition(" ")
    if verb != "run":
        return None
    # Speech transcription often adds a final period. Prefer the exact name.
    if exact or name in routines:
        return routines.get(name)
    return routines.get(name.removesuffix("."))


async def replay(brain, routine: Routine | Replay) -> RunResult | None:
    """None means the planner can take over. Never retry a possibly posted action.
    A replay posts input like a run, so it holds the acting lock (safety/acting.py)."""
    with brain.acting():
        result = await _replay(brain, routine)
    # Whatever path returned: once a stop or the kill switch is in force the
    # replay ends as stopped, never done, an error, or None (None hands off to
    # a new planner, with its own kill switch, that would act again).
    if _halted(brain.executor.s, brain) and (result is None or result.status != "stopped"):
        return RunResult("stopped")
    return result


def _halted(session, brain) -> bool:
    return session.guard_tripped() or session.stopping or brain.killswitch.stopped


def _stopped(session, brain) -> bool:
    """`_halted`, or an interrupt. Not read after a line the client refused:
    the dispatcher interrupts the run itself then (`command rejected`), and a
    stale target or a recoverable refusal still hands off to the planner."""
    return _halted(session, brain) or brain.interrupted.is_set()


async def _screen(brain):
    """The newest frame and the table read with it, or None twice."""
    frame = brain.ring.newest()
    if frame is None or brain.elements is None:
        return None, None
    table = await brain.elements.wait_for(frame.seq, frame.width, frame.height)
    frame = brain.ring.newest()
    if table is None or frame is None or table.frame_seq != frame.seq or not table.fits(frame.width, frame.height):
        return None, None
    return frame, table


async def _later(brain, wait_s: float, good):
    """`good(frame, table)` on the newest screen, and on newer ones for up to `wait_s`."""
    until = brain.clock.now() + wait_s
    while True:
        frame, table = await _screen(brain)
        found = good(frame, table) if table is not None else None
        left = until - brain.clock.now()
        if found or left <= 0 or brain.added.new or _stopped(brain.executor.s, brain):
            return found, frame, table
        seq = frame.seq if frame else -1
        # In short waits: a page that sends nothing new must not hold up a stop or new words.
        await brain.ring.wait_for(lambda f, seq=seq: f.seq > seq, min(left, 0.25))


async def _replay(brain, routine: Routine | Replay) -> RunResult | None:
    session = brain.executor.s
    brain.task = routine.request
    if not await brain.ring.wait_first():
        return RunResult("error", error="No screen frame for this routine")
    for index, step in enumerate(routine.steps, 1):
        if _stopped(session, brain):
            return RunResult("stopped")
        # Frames held by the app: the newest is from before the hold, so no
        # step resolves on it. Wait for a newer one, or stop and name the cause.
        why = await brain._wait_frames()
        if _stopped(session, brain):
            return RunResult("stopped")  # _wait_frames gives up on the kill switch too: a stop, not a hold
        if why is not None:
            return RunResult("error", error=f"the app stopped sending the screen: {why}")
        if step.action == "plan" or brain.added.new:  # a model, not a replay, follows new words
            return None
        learned = isinstance(step, Bound)
        if learned and step.role == APP:  # nothing has to be on screen yet
            frame, table = await _screen(brain)
            frame = frame or brain.ring.newest()
            cmd = step.opens(frame.width, frame.height)
        else:
            cmd, frame, table = await _later(
                brain, SLOW_S if learned else 0, lambda _, t, step=step: step.resolve(t, routine.request)
            )
        if _stopped(session, brain):
            return RunResult("stopped")
        if cmd is None:
            return None
        brain.table = table
        now = brain.clock.now()
        timing = ActionTiming(1, index, cmd.raw, frame.t, now, now, now, now)
        await brain._dispatch(cmd, timing, frame)
        error = timing.extra.get("error")
        if timing.extra.get("skipped"):
            # A stop or interrupt landed while the line waited for the gate or
            # the send: it was never sent, so the replay neither moves on nor
            # counts it as done.
            return RunResult("stopped")
        if brain.added.new and not error and timing.extra.get("verdict") == "deny":
            return None  # asked about this step, the user said something else
        if brain.killswitch.stopped or timing.extra.get("verdict") not in ("allow", "confirm"):
            return RunResult("stopped", "routine action refused")
        if error and _halted(session, brain):
            return RunResult("stopped")
        if not error and _stopped(session, brain):
            return RunResult("stopped")  # sent, then stopped: no next step
        if error:
            # The ordinary dispatcher waits for a newer frame on stale_target.
            # Only explicit, unposted refusals can hand off to the planner.
            if error == "stale_target" or recoverable(error, session.mode):
                return None
            return RunResult("stopped", "routine action failed")
        if index < len(routine.steps) and not brain.cfg.dry_run:
            # A changed or unchanged table must correspond to a subsequent frame.
            if not await brain.ring.wait_for(lambda f, seq=frame.seq: f.seq > seq, brain.cfg.app_response_timeout_s):
                return RunResult("stopped") if _stopped(session, brain) else None
        if learned and step.changed and not brain.cfg.dry_run:
            was = signature(table)
            seen, *_ = await _later(brain, SLOW_S, lambda _, t, was=was: signature(t) != was)
            # An app that was open already looks the same: the next step finds its controls or hands over.
            if not seen and step.role != APP:
                return RunResult("stopped") if _stopped(session, brain) else None  # it did nothing this time
    if _stopped(session, brain):
        return RunResult("stopped")  # after the last step: never reported as done
    if getattr(routine, "ends", "") or brain.added.new:
        return None  # the model reads the answer, or does the rest
    summary = "Done, the same way as last time." if isinstance(routine, Replay) else "Routine finished"
    result = RunResult("done", summary, commands=len(routine.steps), timings=brain.timings)
    brain._log("run_done", status=result.status, summary=result.summary, turns=0, commands=result.commands)
    return result


def handoff(brain, routine: Routine | Replay) -> str:
    completed = sum(not t.extra.get("error") for t in brain.timings)
    if isinstance(routine, Replay):
        return routine.handoff(completed)
    step = routine.steps[completed]
    label = f" Next target (untrusted app text): {step.role} {step.label!r}." if step.label else ""
    return (
        f"Saved routine: {completed} of {len(routine.steps)} actions already completed. "
        "Check the current screen and finish the original request without repeating successful actions." + label
    )
