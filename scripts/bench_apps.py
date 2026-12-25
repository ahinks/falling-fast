"""Everyday Linux apps on the assistant's own hidden desktop.

    python scripts/bench_apps.py --out benchmarks/live/desktop-apps.json
    python scripts/bench_apps.py --app kcalc --rounds 1 --work FOLDER       # one app, logs kept

Each run is the real brain, the real Linux client (its example own_desktop_task)
and a real app with a fresh home folder. NO MODEL DECIDES ANYTHING HERE: the
model is a small server in this file that answers with command lines written
beforehand, the way a model writes them. It finds each control by the kind and
name the element list gives it, and waits while the list does not have it. So
this measures the hands and the eyes (does the app open, are its controls
listed, do presses and typing land), and says nothing about a model's judgement.

What the app did is judged from its result: the file it saved, the folder it
made, the setting it stored, or, where nothing is stored, what its window says
through accessibility. While a task runs, the pointer, the focus and the windows
of the desktop this was started from are watched: none may change. After each
run no program of it may be left.

Run it inside `dbus-run-session` with a DISPLAY (Xvfb will do), as
clients/linux/scripts/e2e.sh does.
"""

import argparse
import contextlib
import ctypes
import json
import os
import re
import signal
import struct
import subprocess
import tempfile
import threading
import time
import zipfile
import zlib
from collections import Counter
from dataclasses import dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from bench_desktop import ROOT, carry_out

PATIENCE_S = 15  # how long a control may take to be listed


# ----------------------------------------------------------------- the script


@dataclass
class Element:
    n: int
    role: str
    name: str
    value: str
    rest: str


ELEMENT = re.compile(r'#(\d+) (\S+)(?: "((?:[^"\\]|\\.)*)")?(?: = "((?:[^"\\]|\\.)*)")?(.*)')
# <button:Save>, <button:Save@2> for the second one, <field:> for one without a
# name. A control is written as #N, and after `double`, which takes only a
# point, as its middle.
PLACE = re.compile(r"<(\w+):([^>]*?)(?:@(\d+))?>")


def listed(context: str) -> list[Element]:
    """The element lines of a turn, as the model reads them."""
    lines = context.partition("Elements (accessibility")[2].splitlines()[1:]
    out = []
    for line in lines:
        if not (m := ELEMENT.fullmatch(line)):
            break
        plain = [re.sub(r"\\(.)", r"\1", g or "") for g in m.group(3, 4)]
        out.append(Element(int(m[1]), m[2], *plain, m[5]))
    return out


def fill(line: str, elements: list[Element]) -> tuple[str, str]:
    """The line with its places as #N, and the first place that is not listed."""
    missing = []

    def number(m: re.Match) -> str:
        role, name, nth = m[1], m[2], int(m[3] or 1)
        found = [e for e in elements if (e.role, e.name) == (role, name) and "(disabled)" not in e.rest]
        if len(found) < nth:
            missing.append(m[0])
            return m[0]
        one = found[nth - 1]
        return " ".join(re.search(r"@(\d+),(\d+)", one.rest).groups()) if line.startswith("double") else f"#{one.n}"

    return PLACE.sub(number, line), "".join(missing[:1])


@dataclass
class Task:
    app: str
    package: str
    toolkit: str
    request: str
    ready: str  # a place that shows the app is open and listed
    steps: list  # each one turn's lines; the first opens the app
    judge: object  # (home, last list) -> (right, what was found)
    prepare: object = None  # home -> None


@dataclass
class Script:
    """Answers one run's requests in the task's order."""

    task: Task
    home: Path
    step: int = 0
    opened: float = 0.0  # when the line that opens the app was sent
    ready_s: float | None = None
    controls: int = 0
    waited: float = 0.0  # since when a place is missing
    stuck: str = ""
    last: list = field(default_factory=list)
    turns: list = field(default_factory=list)

    def answer(self, context: str) -> str:
        now, elements = time.monotonic(), listed(context)
        self.last = elements or self.last
        if self.opened and self.ready_s is None and not fill(self.task.ready, elements)[1]:
            self.ready_s, self.controls = round(now - self.opened, 1), len(elements)
        lines = self.next(now, elements)
        self.turns.append((context, lines))
        return lines

    def next(self, now: float, elements: list[Element]) -> str:
        if self.stuck or self.step >= len(self.task.steps):
            return 'done "finished"'
        lines, missing = [], ""
        for line in [self.task.ready, *self.task.steps[self.step]] if self.step == 1 else self.task.steps[self.step]:
            line, lack = fill(line.replace("HOME", str(self.home)), elements)
            missing = missing or lack
            lines.append(line)
        if missing:
            self.waited = self.waited or now
            if now - self.waited > PATIENCE_S:
                self.stuck = f"step {self.step + 1}: {missing} is not listed"
                return 'done "stuck"'
            return "wait 250"
        if self.step == 1:
            lines = lines[1:]
        self.waited = 0.0
        self.step += 1
        self.opened = self.opened or now
        return "\n".join(lines)


class Model(BaseHTTPRequestHandler):
    """An OpenAI-compatible server around a `Script`."""

    script: Script

    def log_message(self, *a):
        pass

    def do_GET(self):
        self.send_error(404)

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        said = body["messages"][-1]["content"]
        if not isinstance(said, str):
            said = "\n".join(part.get("text", "") for part in said)
        lines = self.script.answer(said)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for part in (dict(choices=[dict(delta=dict(content=lines + "\n"))]), dict(choices=[], usage={})):
            self.wfile.write(f"data: {json.dumps(part)}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")


# -------------------------------------------------------- the person's desktop


class Person:
    """What the desktop this was started from shows: pointer, focus, windows."""

    def __init__(self):
        self.x = x = ctypes.CDLL("libX11.so.6")
        x.XOpenDisplay.restype = ctypes.c_void_p
        x.XDefaultRootWindow.restype = ctypes.c_ulong
        self.d = ctypes.c_void_p(x.XOpenDisplay(None))
        if not self.d:
            raise SystemExit("needs a DISPLAY")
        self.root = ctypes.c_ulong(x.XDefaultRootWindow(self.d))
        self.seen, self.on = [], True

    def look(self) -> dict:
        x, one = self.x, ctypes.c_ulong
        root, child, focus, parent, n = one(), one(), one(), one(), ctypes.c_uint()
        at = [ctypes.c_int() for _ in range(5)]
        x.XQueryPointer(self.d, self.root, *map(ctypes.byref, (root, child, *at)))
        x.XGetInputFocus(self.d, ctypes.byref(focus), ctypes.byref(at[4]))
        kids = ctypes.POINTER(one)()
        x.XQueryTree(self.d, self.root, *map(ctypes.byref, (root, parent, kids, n)))
        windows = [int(kids[i]) for i in range(n.value)]
        if kids:
            x.XFree(kids)
        return dict(pointer=[at[0].value, at[1].value], focus=focus.value, windows=windows)

    def settle(self) -> None:
        """Wait until it has stayed the same for a second (at most 15)."""
        end, last, since = time.monotonic() + 15, self.look(), time.monotonic()
        while time.monotonic() < min(end, since + 1):
            time.sleep(0.1)
            if (now := self.look()) != last:
                last, since = now, time.monotonic()

    def watch(self):
        while self.on:
            now = self.look()
            if not self.seen or self.seen[-1] != now:
                self.seen.append(now)
            time.sleep(0.05)

    def unchanged(self) -> dict:
        return {k: all(s[k] == self.seen[0][k] for s in self.seen) for k in ("pointer", "focus", "windows")}


# ------------------------------------------------------------------- the apps


def shows(want: str):
    """Judges by what the window says: a field's text or a label."""

    def judge(home, last):
        said = [e.value if e.role == "field" else e.name for e in last if e.role in ("field", "text")]
        return want in [s.strip() for s in said], want if want in said else said[:8]

    return judge


def saved(path: str, want: str):
    """Judges by the text file at `path` in the home."""

    def judge(home, last):
        file = home / path
        found = file.read_text().rstrip("\n") if file.is_file() else None
        return found == want, found

    return judge


def folder_made(path: str):
    return lambda home, last: ((home / path).is_dir(), path if (home / path).is_dir() else None)


def sheet(want: list[str]):
    """Judges by the values of the cells in the saved spreadsheet, in order."""

    def judge(home, last):
        file = home / "Documents/budget.ods"
        if not file.is_file():
            return False, None
        content = zipfile.ZipFile(file).read("content.xml").decode()
        found = re.findall(r'office:value="([^"]+)"', content)
        return found == want and "of:=[.A1]+[.A2]" in content, found

    return judge


def setting(schema: str, key: str, want: str):
    def judge(home, last):
        env = {**os.environ, "HOME": str(home)}
        out = subprocess.run(["gsettings", "get", schema, key], env=env, capture_output=True, text=True)
        return out.stdout.strip() == want, out.stdout.strip()

    return judge


def picture(home: Path) -> None:
    """A small PNG, Pictures/garden.png."""
    w, h = 320, 200
    rows = b"".join(
        b"\0" + bytes((x * 255 // w, y * 255 // h, 90)[c] for x in range(w) for c in range(3)) for y in range(h)
    )
    out = b"\x89PNG\r\n\x1a\n"
    for kind, data in (
        (b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)),
        (b"IDAT", zlib.compress(rows)),
        (b"IEND", b""),
    ):
        out += struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    (home / "Pictures/garden.png").write_bytes(out)


def presses(*names: str) -> list[str]:
    return [f"press <button:{n}>" for n in names]


TEXT = "eggs and milk"
FILE = "Documents/list.txt"

TASKS = {
    "kcalc": Task(
        "KCalc",
        "kcalc",
        "Qt 6",
        "Work out 12 times 34 plus 5 in KCalc.",
        "<button:One>",
        [
            ['open "KCalc"'],
            presses("One", "Two", "Multiply", "Three", "Four"),
            presses("Add", "Five", "Equals"),
            ["wait 300"],
        ],
        shows("413"),
    ),
    "gnome-calculator": Task(
        "Calculator",
        "gnome-calculator",
        "GTK 4",
        "Work out 12 times 34 plus 5 in Calculator.",
        "<button:1>",
        [['open "Calculator"'], presses("1", "2", "×", "3", "4"), presses("+", "5", "="), ["wait 300"]],
        shows("413"),
    ),
    "kate": Task(
        "Kate",
        "kate",
        "Qt 6",
        "Write a list in Kate and save it.",
        "<button:New File>",
        [
            ['open "Kate"'],
            ["press <button:New File>"],
            ["focus <field:Untitled>", f'type "{TEXT}"', "key ctrl+s"],
            ["focus <field:File name:>", "key ctrl+a", f'type "HOME/{FILE}"'],
            ["press <button:Save>"],
            ["wait 500"],
        ],
        saved(FILE, TEXT),
    ),
    "gnome-text-editor": Task(
        "Text Editor",
        "gnome-text-editor",
        "GTK 4",
        "Write a list in Text Editor and save it.",
        "<field:>",
        [
            ['open "Text Editor"'],
            ["focus <field:>", f'type "{TEXT}"', "key ctrl+s"],
            ["focus <field:Name:>", "key ctrl+a", f'type "HOME/{FILE}"', "press <button:Save>"],
            ["wait 500"],
        ],
        saved(FILE, TEXT),
    ),
    "mousepad": Task(
        "Mousepad",
        "mousepad",
        "GTK 3",
        "Write a list in Mousepad and save it.",
        "<menuitem:File>",
        [
            ['open "Mousepad"'],
            ["focus <field:>", f'type "{TEXT}"', "press <menuitem:File>"],
            ["press <menuitem:Save As...>"],
            ["focus <field:>", "key ctrl+a", f'type "HOME/{FILE}"'],
            ["press <button:Save>"],
            ["wait 500"],
        ],
        saved(FILE, TEXT),
    ),
    "dolphin": Task(
        "Dolphin",
        "dolphin",
        "Qt 6",
        "Make a folder Trips in Documents with Dolphin.",
        "<row:Documents>",
        [
            ['open "Dolphin"'],
            ["double <row:Documents>"],
            ["wait 500", "key ctrl+shift+n"],
            ["focus <field:Enter folder name>", "key ctrl+a", 'type "Trips"', "press <button:OK>"],
            ["wait 500"],
        ],
        folder_made("Documents/Trips"),
    ),
    "thunar": Task(
        "Thunar",
        "thunar",
        "GTK 3",
        "Make a folder Trips with Thunar.",
        "<menuitem:File>",
        [
            ['open "Thunar"'],
            ["press <menuitem:File>"],
            ["press <menuitem:Create Folder...>"],
            ["focus <field:>", "key ctrl+a", 'type "Trips"', "press <button:Create>"],
            ["wait 500"],
        ],
        folder_made("Trips"),
    ),
    "libreoffice-calc": Task(
        "LibreOffice Calc",
        "libreoffice-calc",
        "LibreOffice's own, in GTK 3",
        "Add 12 and 30 in a new spreadsheet and save it.",
        "<menuitem:File>",
        [
            ['open "LibreOffice Calc"'],
            ["wait 1500", "key escape"],
            ['type "12"', "key down", 'type "30"', "key down", 'type "=A1+A2"', "key tab"],
            ["press <menuitem:File>"],
            ["press <menuitem:Save As...>", "wait 1500"],
            ["focus <field:>", "key ctrl+a", 'type "HOME/Documents/budget.ods"', "press <button:Save>"],
            ["wait 1500"],
        ],
        sheet(["12", "30", "42"]),
    ),
    "gnome-tweaks": Task(
        "Tweaks",
        "gnome-tweaks",
        "GTK 4 with libadwaita",
        "Stop new windows from opening in the middle, in Tweaks.",
        "<row:Windows>",
        [
            ['open "Tweaks"'],
            ["press <row:Windows>"],
            ["press <checkbox:Center New Windows>"],
            ["wait 500"],
        ],
        setting("org.gnome.mutter", "center-new-windows", "false"),
    ),
    "loupe": Task(
        "Image Viewer",
        "loupe",
        "GTK 4 with libadwaita",
        "Open the picture garden.png in Image Viewer.",
        "<button:Open Files…>",
        [
            ['open "Image Viewer"'],
            ["press <button:Open Files…>"],
            ['type "HOME/Pictures"', "press <button:Open>"],
            ["press <cell:garden.png>", "press <button:Open>"],
            ["wait 1500"],
        ],
        shows("garden.png"),
        picture,
    ),
}


def landed(turns: list, log: str) -> dict:
    """How the lines that press or focus a control were carried out, and the
    text and keys: through accessibility, or by the hidden desktop's own mouse
    and keyboard (never the person's). Each line sent is one command of the client's log, in order."""
    sent = [line for _, lines in turns for line in lines.splitlines() if line.strip() and not line.startswith("done")]
    done = re.findall(r"^c_\d+ ok=(\w+) via=(\S*)", log, re.M)
    out = Counter()
    for line, (ok, via) in zip(sent, done, strict=False):
        verb = line.split()[0]
        if verb in ("press", "focus", "double"):
            out["refused" if ok != "true" else "mouse" if via == "hid-events" else "without_mouse"] += 1
        elif verb in ("type", "key"):
            out["keyboard" if ok == "true" else "refused"] += 1
    return dict(out)


def left_running(folder: Path) -> list[str]:
    """What still runs of this round once the client has ended, by program:
    everything started for it has `folder` as its home. It gets 3 seconds to
    end, then it is stopped here, so that no round finds what another left."""
    home = f"HOME={folder}".encode()

    def ours() -> dict[int, str]:
        out = {}
        for proc in Path("/proc").glob("[0-9]*"):
            with contextlib.suppress(OSError):  # it ended, or is not ours to read
                if home in (proc / "environ").read_bytes().split(b"\0"):
                    out[int(proc.name)] = (proc / "comm").read_text().strip()
        return out

    until = time.monotonic() + 3
    while (left := ours()) and time.monotonic() < until:
        time.sleep(0.2)
    for pid in left:
        with contextlib.suppress(ProcessLookupError):
            os.kill(pid, signal.SIGKILL)
    return sorted(left.values())


def one(name: str, args, folder: Path, server) -> dict:
    task = TASKS[name]
    for made in ("Documents", "Pictures", "data"):
        (folder / made).mkdir(parents=True)
    if task.prepare:
        task.prepare(folder)
    script = Script(task, folder)
    server.RequestHandlerClass.script = script
    person = Person()
    person.settle()
    watch = threading.Thread(target=person.watch)
    watch.start()
    begun = time.monotonic()
    try:
        out = carry_out(task.request, args, folder, [], {"FALLINGFAST_MAX_TURNS": "200"}, 240)
    finally:
        person.on = False
        watch.join()
    (folder / "client.log").write_text(out.stdout + out.stderr)
    (folder / "person.json").write_text(json.dumps(person.seen))
    (folder / "turns.txt").write_text("\n\n".join(f"{c}\n>>>\n{a}" for c, a in script.turns))
    right, found = task.judge(folder, script.last)
    row = dict(app=name, passed=right, found=found, open_s=script.ready_s, controls=script.controls)
    row |= dict(stuck=script.stuck, landed=landed(script.turns, out.stdout), user_desktop_unchanged=person.unchanged())
    row["seconds"] = round(time.monotonic() - begun, 1)
    row["left_running"] = left_running(folder)
    if right:  # what is left of an app that failed stays in --work
        row.pop("stuck")
    elif error := re.search(r"brain error (.*)", out.stdout + out.stderr):
        row["error"] = error[1][:200]  # not the app, perhaps: the brain itself may have broken
    print(f"{'pass' if right else 'FAIL'}  {json.dumps(row)}", flush=True)
    return row


def version(package: str) -> str:
    """Of an installed Debian package, or "" where there is none."""
    asked = ["dpkg-query", "-W", "-f=${source:Upstream-Version}", package]
    return subprocess.run(asked, capture_output=True, text=True).stdout


def summary(name: str, runs: list[dict]) -> dict:
    task, lines = TASKS[name], Counter()
    for run in runs:
        lines.update(run["landed"])
    return dict(
        app=name,
        version=version(task.package),
        toolkit=task.toolkit,
        request=task.request,
        passed=sum(r["passed"] for r in runs),
        rounds=len(runs),
        open_s=[r["open_s"] for r in runs],
        controls=[r["controls"] for r in runs],
        landed=dict(lines),
        user_desktop_unchanged=all(all(r["user_desktop_unchanged"].values()) for r in runs),
        left_running=sum(len(r["left_running"]) for r in runs),
    )


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--client", default=str(ROOT / "clients/target/debug/examples/own_desktop_task"))
    p.add_argument("--app", action="append", choices=TASKS)
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--date", default=time.strftime("%Y-%m-%d"), help="the day written to --out")
    p.add_argument("--work", type=Path, help="keep the logs here")
    p.add_argument("--out", type=Path)
    args = p.parse_args()
    args.model = "openai-compatible:script"
    server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    args.url = f"http://127.0.0.1:{server.server_port}/v1"
    work = args.work or Path(tempfile.mkdtemp(prefix="bench-apps-"))
    runs = []
    for k in range(args.rounds):
        for name in args.app or TASKS:
            runs.append(dict(round=k + 1) | one(name, args, work / f"{name}-{k + 1}", server))
    apps = [summary(name, [r for r in runs if r["app"] == name]) for name in args.app or TASKS]
    print(f"{sum(r['passed'] for r in runs)} of {len(runs)} right")
    if args.out:
        packages = ["xvfb", "openbox", "at-spi2-core", "libgtk-4-1", "libgtk-3-0t64", "libqt6core6t64"]
        system = dict(line.split("=", 1) for line in Path("/etc/os-release").read_text().splitlines() if "=" in line)
        about = dict(
            what="No model decides here: the lines are written beforehand. This measures the hands and the eyes.",
            date=args.date,
            system=system["PRETTY_NAME"].strip('"'),
            versions={p: version(p) for p in packages},
            rounds=args.rounds,
        )
        args.out.write_text(json.dumps(about | dict(apps=apps, runs=runs), indent=1, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    main()
