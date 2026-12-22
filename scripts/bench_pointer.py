"""How often a pointer model presses the right control, and how long it takes.

    python scripts/bench_pointer.py dexter:ws://127.0.0.1:8770/ws
    python scripts/bench_pointer.py vlm:ollama:qwen3-vl:4b-instruct

29 instructions as the planner writes them, on six pictures of everyday screens
(benchmarks/pointer, made by make.mjs there) whose controls have a known place.
The app's own pointer lanes run them as in Dry-run: nothing is clicked, the run
ends at the first press, and a press inside the control is a hit. The pictures
are ours and go only to the server you name.

Dexter steers a cursor in real time, so a slow computer also makes it miss.
`--no-hurry` stops its clock while the server thinks: that is how well it can
point, not how it does on this computer.
"""

from __future__ import annotations

import argparse
import asyncio
import json
import os
import platform
import statistics
import sys
import time
import uuid
from collections import deque
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))

from fallingfast.config import Config  # noqa: E402
from fallingfast.elements import ElementTable  # noqa: E402
from fallingfast.point import wire  # noqa: E402
from fallingfast.point.dexter import PRESSES, DexterPointer, PointResult, _cursor_px, _Steps  # noqa: E402
from fallingfast.point.gestures import Lane, classify  # noqa: E402
from fallingfast.point.listed import beside, line_for  # noqa: E402
from fallingfast.point.vlm import VlmPointer, spec_parts  # noqa: E402
from fallingfast.point.wire import Rect  # noqa: E402
from fallingfast.types import Frame  # noqa: E402

FOLDER = Path(__file__).resolve().parents[1] / "benchmarks" / "pointer"
SIZE = (1280, 800)
NO_HURRY_FRAMES = 12  # seconds of Dexter's own time


class Still:
    """A ring that always holds the one picture."""

    def __init__(self, jpeg: bytes):
        self.frame = Frame(jpeg, *SIZE, 0.0, 1)

    def newest(self) -> Frame:
        return self.frame


def pointer_for(spec: str, seconds: float):
    lane, _, rest = spec.partition(":")
    if lane == "dexter":
        return DexterPointer(rest, key=os.environ.get("FALLINGFAST_DEXTER_KEY"), max_seconds=seconds)
    if lane == "vlm":
        return VlmPointer(*spec_parts(rest), Config.load())
    raise SystemExit("name a pointer: dexter:ws://host:port/ws or vlm:vendor:model")


async def no_hurry(pointer: DexterPointer, instruction: str, frames: Still, dispatch) -> PointResult:
    """One instruction with Dexter's clock standing still while it thinks."""
    frame = frames.newest()
    img = pointer._source(frame)
    ws = await pointer._open()
    result = PointResult("timeout")
    try:
        await ws.send(wire.config(pointer.package_version))
        _, cfg = await pointer._expect(ws, {"server_config"}, 10)
        whole = Rect(0, 0, *SIZE)
        await ws.send(wire.view(whole, whole))
        _, capture = await pointer._expect(ws, {"view_set"}, 10)
        lane = Lane(capture, cursor=(capture.x + capture.w // 2, capture.y + capture.h // 2))
        await ws.send(wire.warmup(pointer._encode(img, capture, lane.cursor)))
        await pointer._expect(ws, {"warmup_done"}, 240)
        sid = "ff_" + uuid.uuid4().hex[:20]
        await ws.send(wire.session("session_begin", sid))
        await pointer._expect(ws, {"session_ready"}, 10)
        await ws.send(wire.instruction(sid, instruction, 0))
        steps, state = _Steps(cfg.request_stride), [0.5, 0.5, 0.0, 0.0, 0.0]
        steps.rows = deque()
        for fid in range(int(NO_HURRY_FRAMES * cfg.control_hz)):
            while steps.rows and steps.rows[0][0] <= fid:
                _, row = steps.rows.popleft()
                state = [row[0], row[1], *(float(v > cfg.button_threshold) for v in row[2:4]), 0.0]
            due = steps.due(fid)
            jpeg = pointer._encode(img, capture, _cursor_px(state, capture))
            await ws.send(wire.obs(sid, jpeg, tuple(state), fid, fid / cfg.control_hz, due))
            if not due:
                continue
            steps.requested(fid)
            t0 = time.perf_counter()
            _, got = await pointer._expect(ws, {"actions"}, 60)
            result.step_ms.append((time.perf_counter() - t0) * 1000)
            result.steps += 1
            steps.take(got, fid)
            if got.step_status in ("complete", "impossible"):
                result.status = "done" if got.step_status == "complete" else "impossible"
                break
            gesture = classify(got.rows, lane.held, cfg.button_threshold, cfg.scroll_threshold, cfg.scroll_gain)
            for line in lane.lines(gesture):
                await dispatch(line)
                if line.split()[0] in PRESSES:
                    result.status = "pressed"
                    return result
    finally:
        await ws.close()
    return result


async def run(args) -> dict:
    targets = json.loads((FOLDER / "targets.json").read_text(encoding="utf-8"))
    if args.only:
        targets = [t for t in targets if t["page"] == args.only]
    controls = json.loads((FOLDER / "controls.json").read_text(encoding="utf-8"))
    rows = []
    for t in targets:
        lines: list[str] = []

        async def dispatch(line: str, lines=lines) -> bool:
            lines.append(line)
            return True

        # The app's own list first, and a click just beside a checkbox set right, as brain/loop.py does.
        table = ElementTable("t", 1, *SIZE, dict(enumerate(controls[t["page"]], 1))) if args.app else None
        listed = line_for(t["instruction"], table)
        frames = Still((FOLDER / f"{t['page']}.jpg").read_bytes())
        pointer = pointer_for(args.pointer, args.seconds)
        t0 = time.perf_counter()
        if listed:
            el = table.get(int(listed.split("#")[1]))
            lines.append(f"click {el['x'] + el['w'] // 2} {el['y'] + el['h'] // 2}")
            r = PointResult("listed")
        elif args.no_hurry:
            r = await no_hurry(pointer, t["instruction"], frames, dispatch)
        else:
            r = await pointer.point(t["instruction"], frames=frames, dispatch=dispatch, stop_after_press=True)
        press = next((line.split() for line in lines if line.split()[0] in PRESSES), None)
        x, y, w, h = t["box"]
        at = [int(press[1]), int(press[2])] if press else None
        at = at and list(beside(t["instruction"], *at, table) or at)
        hit = bool(at and press[0] == "click" and x <= at[0] <= x + w and y <= at[1] <= y + h)
        rows.append(
            {**t, "hit": hit, "press": " ".join(press) if press else None, "status": r.status, "detail": r.detail}
            | {"steps": r.steps, "seconds": round(time.perf_counter() - t0, 2)}
            | {"step_ms": [round(v) for v in r.step_ms], "input_tokens": r.input_tokens}
        )
        print(
            f"{'hit ' if hit else 'MISS'} {rows[-1]['seconds']:6.1f} s  {t['page']}: {t['instruction']}  {press or r.status}"
        )
    steps = [v for r in rows for v in r["step_ms"]]
    return {
        "pointer": args.pointer.split(":")[0] + ("" if args.pointer.startswith("dexter") else args.pointer[3:]),
        "no_hurry": args.no_hurry,
        "app": args.app,
        "listed": sum(r["status"] == "listed" for r in rows),
        "note": args.note,
        "cpu": f"{cpu_name()}, {os.cpu_count()} threads",
        "hits": sum(r["hit"] for r in rows),
        "of": len(rows),
        "median_seconds": round(statistics.median(r["seconds"] for r in rows), 2),
        "median_step_ms": round(statistics.median(steps)) if steps else None,
        "rows": rows,
    }


def cpu_name() -> str:
    """What the processor calls itself, for the results."""
    try:
        if os.name == "nt":
            import winreg

            with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0") as key:
                return str(winreg.QueryValueEx(key, "ProcessorNameString")[0]).strip()
        lines = Path("/proc/cpuinfo").read_text(encoding="utf-8").splitlines()
        return next(line.split(":", 1)[1].strip() for line in lines if line.startswith("model name"))
    except (OSError, StopIteration):
        return platform.machine()


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("pointer", help="dexter:ws://host:port/ws or vlm:vendor:model")
    p.add_argument("--no-hurry", action="store_true", help="stop Dexter's clock while it thinks")
    p.add_argument("--app", action="store_true", help="as the app does it: its own list of controls first")
    p.add_argument("--seconds", type=float, default=20.0, help="time limit per instruction (the app's is 20)")
    p.add_argument("--only", help="one of the pictures: settings, mail, toolbar, table, calendar, dialog")
    p.add_argument("--note", default="", help="what the computer is, for the results file")
    p.add_argument("--out", type=Path, help="write the raw results here")
    args = p.parse_args()
    if args.no_hurry and not args.pointer.startswith("dexter:"):
        p.error("--no-hurry is for dexter")
    result = asyncio.run(run(args))
    print(f"\n{result['hits']} of {result['of']} right, median {result['median_seconds']} s", end="")
    print(f", {result['median_step_ms']} ms a step" if result["median_step_ms"] else "")
    if args.out:
        args.out.write_text(json.dumps(result, indent=1) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
