"""A cloud model that decides and Dexter that points, on real desktop windows.

    python scripts/bench_desktop.py --url http://127.0.0.1:PORT/v1 --dexter ws://127.0.0.1:8770/ws --out FILE
    python scripts/bench_desktop.py --url http://127.0.0.1:PORT/v1 --out FILE        # the same without Dexter

Each run is the real brain, the real Linux client (its example own_desktop_task)
and a real GTK window on the assistant's hidden desktop. The window has a form
whose controls have names and a drawn picture whose parts have none, so part of
every task but one has to be found by looking (bench_desktop_app.py). Code judges
what the window saved. --url is an OpenAI-compatible server; a live agent can
be one (scripts/bench_live_model). Its log holds the tokens.
Run it inside `dbus-run-session` with a DISPLAY (Xvfb will do), as
clients/linux/scripts/e2e.sh does.
"""

import argparse
import json
import os
import shlex
import signal
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "scripts" / "bench_desktop_app.py"
SCENES = ("map", "paint", "calendar", "switches", "seats")
# id: scene, request, what the window must have saved
TASKS = {
    "map-harbour": (
        "map",
        "choose Harbour on the map, put Anna in Name and save",
        dict(picked=["Harbour"], name="Anna"),
    ),
    "map-quarry": (
        "map",
        "choose Quarry on the map, turn on Remind me and save",
        dict(picked=["Quarry"], remind=True),
    ),
    "paint-purple": (
        "paint",
        "pick the purple colour, name it Poster and save",
        dict(picked=["purple"], name="Poster"),
    ),
    "calendar-17": (
        "calendar",
        "pick the 17th, write Dentist as the note and save",
        dict(picked=["17"], note="Dentist"),
    ),
    "switches-two": (
        "switches",
        "turn on Night mode and Automatic backup, then save",
        dict(picked=["Automatic backup", "Night mode"]),
    ),
    "seat-c5": ("seats", "take seat C5 for Lee (the name) and save", dict(picked=["C5"], name="Lee")),
    "form-only": (
        "map",
        "set Name to Ines, Note to Call back, turn on Remind me and save, without choosing a place",
        dict(picked=[], name="Ines", note="Call back", remind=True),
    ),
}

POINT_KEYS = ("instruction", "status", "listed", "lines", "steps", "step_ms", "first_press_ms")


def port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def right(saved, want) -> bool:
    empty = {"picked": [], "name": "", "note": "", "remind": False}
    return saved == empty | want


def carry_out(request: str, args, folder: Path, brain: list[str], more_env: dict, seconds: int):
    """The real brain and the real client for one request, with `folder` as the
    home and `brain` as more of the brain's arguments. The ended client."""
    run = tempfile.mkdtemp(prefix="ffb-")  # sockets: a short path
    at = port()
    env = {
        **{k: v for k, v in os.environ.items() if not k.startswith("FALLINGFAST_")},
        "HOME": str(folder),
        "XDG_DATA_HOME": str(folder / "data"),
        "XDG_RUNTIME_DIR": run,
        "PYTHONPATH": str(ROOT / "src"),
        "FALLINGFAST_OWN_DESKTOP": "xvfb",
        "FALLINGFAST_OPENAI_COMPATIBLE_BASE_URL": args.url,
        "FALLINGFAST_MAX_SECONDS": str(seconds + 300),
        **more_env,
    }
    brain = [sys.executable, "-m", "fallingfast", "serve", "--port", str(at), "--provider", args.model, *brain]
    with (folder / "brain.log").open("w") as log:
        server = subprocess.Popen([*brain, "--runs-dir", str(folder / "runs")], env=env, stdout=log, stderr=log)
        try:
            for _ in range(200):
                try:
                    socket.create_connection(("127.0.0.1", at), 1).close()
                    break
                except OSError:
                    time.sleep(0.1)
            client = [*shlex.split(args.client), f"ws://127.0.0.1:{at}/v1/session", str(seconds), request]
            return subprocess.run(client, env=env, capture_output=True, text=True, timeout=seconds + 100)
        finally:
            server.send_signal(signal.SIGINT)
            try:
                server.wait(10)
            except subprocess.TimeoutExpired:
                server.kill()


def one(name: str, args, folder: Path) -> dict:
    scene, words, want = TASKS[name]
    apps = folder / "data" / "applications"
    apps.mkdir(parents=True)
    states = {s: folder / f"{s}.json" for s in SCENES}
    for s, state in states.items():
        command = " ".join(f'"{part}"' for part in (args.app_python, APP, s, state))
        (apps / f"bench-{s}.desktop").write_text(
            f"[Desktop Entry]\nType=Application\nName=Planner {s.title()}\nExec={command}\nStartupWMClass=bench-{s}\n"
        )
    request = f"Open Planner {scene.title()}, {words}."
    pointer = ["--pointer", f"dexter:{args.dexter}"] if args.dexter else []
    slow = {"FALLINGFAST_POINTER_MAX_SECONDS": str(args.pointer_seconds)}
    begun = time.monotonic()
    out = carry_out(request, args, folder, pointer, slow, 1200)
    state = states[scene]
    saved = json.loads(state.read_text())["saved"] if state.exists() else None
    said = out.stdout.splitlines()
    points = []
    for file in (folder / "runs").rglob("*.jsonl"):
        for line in file.read_text().splitlines():
            event = json.loads(line)
            if "point" in (event.get("kind"), event.get("type"), event.get("event")):
                points.append({k: event.get(k) for k in POINT_KEYS})
    row = dict(task=name, request=request, passed=right(saved, want), saved=saved, points=points)
    row |= dict(seconds=round(time.monotonic() - begun, 1), log=said[-12:])
    print(f"{'pass' if row['passed'] else 'FAIL'}  {name}  {row['seconds']} s  {saved}", flush=True)
    if out.returncode:
        print(out.stderr[-600:], flush=True)
    return row


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--url", required=True, help="the model's OpenAI-compatible server")
    p.add_argument("--model", default="openai-compatible:model")
    p.add_argument("--dexter", help="Dexter's address; without it the model clicks by itself")
    p.add_argument("--client", default=str(ROOT / "clients/target/debug/examples/own_desktop_task"))
    p.add_argument("--app-python", default="/usr/bin/python3", help="a Python with PyGObject and pycairo")
    p.add_argument("--pointer-seconds", type=float, default=20, help="how long Dexter may take for one step")
    p.add_argument("--task", action="append", choices=TASKS)
    p.add_argument("--work", type=Path, help="keep the logs here")
    p.add_argument("--out", type=Path)
    args = p.parse_args()
    work = args.work or Path(tempfile.mkdtemp(prefix="bench-desktop-"))
    runs = [one(name, args, work / name) for name in args.task or TASKS]
    print(f"{sum(r['passed'] for r in runs)} of {len(runs)} right")
    if args.out:
        args.out.write_text(json.dumps(dict(dexter=bool(args.dexter), runs=runs), indent=1) + "\n")


if __name__ == "__main__":
    main()
