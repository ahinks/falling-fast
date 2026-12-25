"""Test Dexter-1 on this computer: one command, one short result to paste back.

    uv run --no-project scripts/dexter_here.py                 # the processor
    uv run --no-project scripts/dexter_here.py --on intel      # Intel graphics
    uv run --no-project scripts/dexter_here.py --on nvidia     # or amd (Linux)

The second half runs as the app does, with a made up everyday load beside it:
half of the processor's threads, each busy half of the time. No computer runs
Falling Fast alone, so that is the number that counts.

It downloads about 5 GB once (the model is 4.4 GB, the rest is PyTorch) into
.scratch/dexter here, starts Dexter on this computer only, shows it our own test
pictures (benchmarks/pointer) and stops it. It never looks at your screen and
never moves your mouse. Delete .scratch/dexter to remove all of it.

The versions are the ones the app installs (clients/tray/src/engines.rs).
"""

import argparse
import json
import os
import re
import socket
import subprocess
import sys
import time
from contextlib import contextmanager, nullcontext
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HOME = ROOT / ".scratch" / "dexter"
PINS = dict(
    re.findall(r'const (\w+): &str = "([^"]+)"', (ROOT / "clients/tray/src/engines.rs").read_text(encoding="utf-8"))
)
# How the app calls it, PyTorch's index, and the device name in PyTorch.
KINDS = {"cpu": ("cpu", "cpu"), "intel": ("xpu", "xpu"), "nvidia": ("cu128", "cuda:0"), "amd": ("rocm7.1", "cuda:0")}
FETCH = (
    "import sys; from huggingface_hub import snapshot_download as get; "
    "get(repo_id=sys.argv[1], revision=sys.argv[2], ignore_patterns=['.gitattributes'])"
)
SERVE = ROOT / "clients/tray/src/dexter_serve.py"  # as the app starts it


def python(venv: Path) -> str:
    return str(venv / ("Scripts/python.exe" if os.name == "nt" else "bin/python"))


def run(*command: str, **env: str) -> None:
    subprocess.run(command, check=True, cwd=ROOT, env={**os.environ, **env})


def install(venv: Path, index: str, done: Path) -> None:
    if done.exists():
        return
    source = f"{PINS['DEXTER_REPO']}/archive/{PINS['DEXTER_COMMIT']}.tar.gz"
    pip = ("uv", "pip", "install", "--python", python(venv))
    run("uv", "venv", "--clear", "--python", PINS["PYTHON"], str(venv))
    torch = [PINS[name + ("_INTEL" if index == "xpu" else "")] for name in ("TORCH", "TORCHVISION")]
    run(*pip, "--index-url", f"https://download.pytorch.org/whl/{index}", *torch)
    override = HOME / "override.txt"
    override.write_text("\n".join(torch), encoding="utf-8")
    parts = [f"dexter-{p} @ {source}#subdirectory=src/{p}" for p in ("interfaces", "server")]
    run(*pip, "--no-sources", "--override", str(override), *parts)
    done.touch()


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


@contextmanager
def everyday_load():
    """Something like a browser and a call beside it. Our own idea of it, not a measured one."""
    spin = "import time\nwhile 1:\n t=time.perf_counter()+.05\n while time.perf_counter()<t: pass\n time.sleep(.05)"
    busy = [subprocess.Popen([sys.executable, "-c", spin]) for _ in range(max(1, (os.cpu_count() or 2) // 2))]
    try:
        yield
    finally:
        for process in busy:
            process.kill()
            process.wait()


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--on", choices=KINDS, default="cpu", help="what runs the model")
    p.add_argument(
        "--only", help="one picture only, for a quick look: settings, mail, toolbar, table, calendar, dialog"
    )
    args = p.parse_args()
    index, device = KINDS[args.on]
    HOME.mkdir(parents=True, exist_ok=True)
    server, brain = HOME / f"server-{args.on}", HOME / "brain"
    hub = {"HF_HOME": str(HOME / "hf"), "HF_HUB_DISABLE_TELEMETRY": "1"}
    install(server, index, HOME / f"server-{args.on}.done")
    if not (HOME / "brain.done").exists():
        run("uv", "venv", "--clear", "--python", PINS["PYTHON"], str(brain))
        run("uv", "pip", "install", "--python", python(brain), "-e", ".")
        (HOME / "brain.done").touch()
    model = (PINS["WEIGHTS_REPO"], PINS["WEIGHTS_REVISION"])
    run(python(server), "-c", FETCH, *model, **hub)

    port, log = free_port(), HOME / "server.log"
    print(f"Starting Dexter on {args.on} (this may take a few minutes) ...", flush=True)
    with log.open("w") as out:
        dexter = subprocess.Popen(
            [python(server), "-I", str(SERVE), *model, str(HOME / "hf" / "hub"), str(port), device],
            stdout=out,
            stderr=out,
            env={**os.environ, **hub, "HF_HUB_OFFLINE": "1"},
        )
    try:
        for _ in range(600):
            if dexter.poll() is not None:
                sys.exit(
                    f"Dexter stopped while starting. The end of its log:\n{log.read_text(errors='replace')[-1500:]}"
                )
            try:
                socket.create_connection(("127.0.0.1", port), 1).close()
                break
            except OSError:
                time.sleep(1)
        print("The speed test the app runs:", flush=True)
        run(python(brain), "-m", "fallingfast", "pointer-time", "--url", f"ws://127.0.0.1:{port}/ws")
        results = []
        for mode in (["--no-hurry"], []):
            out = HOME / f"result-{args.on}{'-no-hurry' if mode else '-busy'}.json"
            print("\nHow well it points:" if mode else "\nAs in the app, on a busy computer:", flush=True)
            only = ["--only", args.only] if args.only else []
            bench = [python(brain), "scripts/bench_pointer.py", f"dexter:ws://127.0.0.1:{port}/ws"]
            with nullcontext() if mode else everyday_load():
                run(*bench, *(mode or ["--app"]), *only, "--note", args.on, "--out", str(out))
            results.append(json.loads(out.read_text(encoding="utf-8")))
    finally:
        dexter.terminate()
        dexter.wait(30)
    exact, live = results
    print("\n----- paste this back -----")
    print(f"Dexter on {args.on}, {exact['cpu']}, {sys.platform}")
    print(f"step {exact['median_step_ms']} ms; points right {exact['hits']} of {exact['of']} without hurry")
    asked = sorted(r["seconds"] for r in live["rows"] if r["status"] != "listed")
    print(f"busy, as in the app: {live['hits']} of {live['of']}, {live['listed']} of them without Dexter")
    print(f"the others: median {asked[len(asked) // 2] if asked else 0} s, step {live['median_step_ms']} ms")


if __name__ == "__main__":
    main()
